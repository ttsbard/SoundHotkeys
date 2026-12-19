//! `ms-input`: the input engine — global hotkeys, key recording and the virtual push to talk.
//!
//! The crate is the port of `src/main/managers/keybindManager.ts` and
//! `src/main/keybindHandler.ts` of `the Electron fork` 2.0, on the Win32 keyboard hook of
//! `app-tts-v2` (`src-tauri/src/soundpanel/hook.rs`) instead of `uIOhook`. It depends on
//! nothing of the application but `ms-core`: what a hotkey plays is done by whatever implements
//! [`HotkeyTarget`], and what has to reach the UI goes through
//! [`EventSink`](ms_core::ports::EventSink).
//!
//! * [`Win32Input`] is the entry point: it runs the hook and implements
//!   [`InputBackend`](ms_core::ports::InputBackend) for the playback engine.
//! * [`hook`] listens to the keyboard and keeps the combination of the keys that are down.
//! * [`handler`] checks the combination against the hotkeys and runs what it sets off.
//! * [`recorder`] reports the keys that are down to the key recording sessions.
//! * [`ptt`] holds the push to talk keys down through `SendInput`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use ms_core::{
    keys,
    models::{KeyRecordingSession, SettingsData},
    ports::{CoreError, EventSink, InputBackend},
};

use hook::{KeyTracker, RawKey};
use ptt::VirtualPtt;
use recorder::KeyRecorder;

mod handler;
mod hook;
mod ptt;
mod recorder;

pub use handler::{HotkeyHandler, HotkeyTarget};

/// What the dispatcher thread of the hook does with a key: the key goes into the combination,
/// and every change of it reaches the recording session — on the way down and on the way up
/// alike, whatever the release setting says; an Escape that goes down under a session gives
/// the session up; and when the event completes a combination, the hotkeys hear of it too,
/// unless a session has the keys, or a text field has the keys that type — a function key
/// types nothing, and the combination it completes sets the hotkeys off whatever the field
/// holds with it — `updateRecordingSessions` before `sendKeybindPressed`, as in the fork.
fn dispatch_key(
    tracker: &Mutex<KeyTracker>,
    recorder: &KeyRecorder,
    handler: &HotkeyHandler,
    text_input_active: &AtomicBool,
    key: RawKey,
) {
    // The tracker hears of every key all the same, so it never loses the keys held or the
    // modifiers; only what the combinations set off is held back.
    let recorder_active = recorder.is_active();
    let text_input_active = text_input_active.load(Ordering::Acquire);
    let handled =
        hook::lock_tracker(tracker).handle_with_recording(key, recorder_active, text_input_active);
    // Escape, as it goes down under a session, gives the session up: the key is what cancels
    // a recording with, and no part of one. Only a press does — the repeat of an Escape held
    // before the session changes nothing, and cancels nothing.
    let cancelled = key.down && handled.changed && key.is_escape() && recorder.cancel();
    // The session hears of every key that changes what is down — a press and a release
    // alike. A session that started in the race between the check above and here takes its
    // keys all the same.
    let recorded = cancelled || (handled.changed && recorder.update_state(&handled.held, key.down));
    let Some(combination) = handled.pressed else {
        return;
    };
    // While a session records, the keys are its own, function keys included. While a text
    // field has the focus, its keys are the ones that type: a combination with a function
    // key in it is the hotkeys', and one without is the field's. Nor is the release of a
    // press that was theirs, once the recording or the typing has ended under it.
    let has_f_key = combination.iter().any(|&code| keys::is_f_key(code));
    let suppressed = recorder_active || (text_input_active && !has_f_key);
    if recorded || suppressed || handled.owned_by_recording {
        log::debug!(
            "hotkey combination {combination:?} suppressed: recorded={recorded} \
             recorder_active={recorder_active} text_input_active={text_input_active} \
             owned_by_recording={}",
            handled.owned_by_recording
        );
        return;
    }
    log::debug!("hotkey combination {combination:?} dispatched");
    handler.handle_keybind_pressed(&combination);
}

/// The input engine: the keyboard hook, what it sets off, and the push to talk. It implements
/// [`InputBackend`] for the playback engine.
pub struct Win32Input {
    tracker: Arc<Mutex<KeyTracker>>,
    recorder: Arc<KeyRecorder>,
    handler: Arc<HotkeyHandler>,
    ptt: VirtualPtt,
    /// Whether a text field of the window has the focus: the dispatcher reads it at every key.
    text_input_active: Arc<AtomicBool>,
    hook: Option<hook::KeyboardHook>,
}

impl Win32Input {
    /// Starts the keyboard hook. `handler` checks every combination that counts as pressed and
    /// runs what it sets off, on the dispatcher thread of the hook; `settings` says whether
    /// hotkeys fire on key release (`processKeysOnRelease`). Fails if Windows does not take
    /// the hook.
    pub fn new(
        handler: Arc<HotkeyHandler>,
        sink: Arc<dyn EventSink>,
        settings: &SettingsData,
    ) -> Result<Self, CoreError> {
        let tracker = Arc::new(Mutex::new(KeyTracker::with_reconciler(
            settings.process_keys_on_release,
            hook::is_key_down,
        )));
        let recorder = Arc::new(KeyRecorder::new(sink));
        let text_input_active = Arc::new(AtomicBool::new(false));
        let listener: hook::KeyListener = {
            let (tracker, recorder, handler, text_input_active) = (
                tracker.clone(),
                recorder.clone(),
                handler.clone(),
                text_input_active.clone(),
            );
            Box::new(move |key| {
                dispatch_key(&tracker, &recorder, &handler, &text_input_active, key)
            })
        };
        let hook = hook::KeyboardHook::start(listener)?;
        Ok(Self {
            tracker,
            recorder,
            handler,
            ptt: VirtualPtt::new(),
            text_input_active,
            hook: Some(hook),
        })
    }

    /// The handler of the hotkeys: its settings and its soundboards are kept current through
    /// it.
    pub fn handler(&self) -> &Arc<HotkeyHandler> {
        &self.handler
    }

    /// `processKeysOnRelease`: whether hotkeys fire on the first key released instead of on the
    /// keys pressed.
    pub fn set_process_keys_on_release(&self, process_keys_on_release: bool) {
        hook::lock_tracker(&self.tracker).set_process_keys_on_release(process_keys_on_release);
    }

    /// Ends every recording session: for a window that goes away before its recorder asks for
    /// its own session to end.
    pub fn stop_all_recording(&self) {
        self.recorder.stop_all();
    }

    pub fn debug_counters() -> (u64, u64, u64) {
        #[cfg(target_os = "windows")]
        {
            hook::platform::debug_counters()
        }
        #[cfg(not(target_os = "windows"))]
        {
            (0, 0, 0)
        }
    }

    /// Stops the keyboard hook and waits for its threads. Keys pressed from here on set nothing
    /// off; the push to talk keeps working. A hook that is stopped already is left alone.
    pub fn stop(&mut self) {
        self.stop_all_recording();
        if let Some(mut hook) = self.hook.take() {
            hook.stop();
        }
    }
}

impl Drop for Win32Input {
    /// Stops the hook, then lets the push to talk go: no key the app pressed stays pressed.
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
        Ok(KeyRecordingSession::tracked(self.recorder.start()))
    }

    fn stop_recording(&self, session_id: &str) {
        self.recorder.stop(session_id);
    }

    fn stop_all_recording(&self) {
        self.recorder.stop_all();
    }

    fn set_text_input_active(&self, active: bool) {
        self.text_input_active.store(active, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use ms_core::{models::ActionName, ports::AppEvent};

    use super::*;

    fn key(vk: u32, down: bool) -> RawKey {
        RawKey {
            vk,
            extended: false,
            down,
        }
    }

    /// The key as the hook reports it with the extended flag (`LLKHF_EXTENDED`): Numpad
    /// Enter, and the right Control and Alt.
    fn key_extended(vk: u32, down: bool) -> RawKey {
        RawKey {
            vk,
            extended: true,
            down,
        }
    }

    /// A sink and a target that write into one log, to see which of them ran first.
    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<String>>>);

    impl Log {
        fn push(&self, entry: String) {
            self.0.lock().unwrap().push(entry);
        }

        fn take(&self) -> Vec<String> {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
    }

    impl EventSink for Log {
        fn emit(&self, event: AppEvent) {
            match event {
                AppEvent::KeyRecordingProgress(args) if args.cancelled => {
                    self.push(format!("recording {} given up", args.uuid));
                }
                AppEvent::KeyRecordingProgress(args) => {
                    let done = if args.completed { " (done)" } else { "" };
                    self.push(format!("recorded {:?}{done}", args.combination));
                }
                other => self.push(other.name().to_owned()),
            }
        }
    }

    impl HotkeyTarget for Log {
        fn run_quick_action(&self, action: ActionName) {
            self.push(format!("action {action:?}"));
        }

        fn set_current_soundboard(&self, uuid: &str) {
            self.push(format!("switch {uuid}"));
        }

        fn play(&self, uuid: &str) {
            self.push(format!("play {uuid}"));
        }
    }

    /// An engine whose hook is not the one that feeds it: the keys are handed to the dispatcher
    /// by hand, so the wiring is tested on any host.
    struct Parts {
        tracker: Arc<Mutex<KeyTracker>>,
        recorder: Arc<KeyRecorder>,
        handler: Arc<HotkeyHandler>,
        text_input_active: Arc<AtomicBool>,
        log: Arc<Log>,
    }

    impl Parts {
        fn start(settings: &SettingsData) -> Self {
            let log = Arc::new(Log::default());
            Self {
                tracker: Arc::new(Mutex::new(KeyTracker::new(
                    settings.process_keys_on_release,
                ))),
                recorder: Arc::new(KeyRecorder::new(log.clone())),
                handler: Arc::new(HotkeyHandler::new(log.clone(), settings, &[])),
                text_input_active: Arc::new(AtomicBool::new(false)),
                log,
            }
        }

        /// What the dispatcher thread of the hook does with a key.
        fn dispatch(&self, key: RawKey) {
            dispatch_key(
                &self.tracker,
                &self.recorder,
                &self.handler,
                &self.text_input_active,
                key,
            );
        }

        /// What [`InputBackend::set_text_input_active`] does.
        fn set_text_input_active(&self, active: bool) {
            self.text_input_active.store(active, Ordering::Release);
        }
    }

    #[test]
    fn the_keys_reach_the_recording_session_and_the_hotkeys_wait() {
        // Ctrl+Space is the hotkey of stopSounds.
        let mut settings = SettingsData::default();
        settings
            .quick_action_keys
            .insert(ActionName::StopSounds, vec![29, 57]);
        let parts = Parts::start(&settings);
        parts.recorder.start();

        parts.dispatch(key(0x11, true)); // Ctrl goes down
        assert_eq!(parts.log.take(), ["recorded [29]"]);

        // Space goes down: the combination is Ctrl+Space, and it is recorded, not run.
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["recorded [29, 57]"]);

        // A repeat of the key that is held says nothing new, and a release that leaves
        // keys held only latches what the recording keeps.
        parts.dispatch(key(0x20, true));
        parts.dispatch(key(0x20, false));
        assert!(parts.log.take().is_empty());

        // The last key that comes up ends the session by itself with a final report.
        parts.dispatch(key(0x11, false));
        assert_eq!(parts.log.take(), ["recorded [29, 57] (done)"]);

        // The session is over: Ctrl goes down unheard, and Space with it is the hotkey
        // again.
        parts.dispatch(key(0x11, true));
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["action StopSounds"]);
        parts.dispatch(key(0x20, false));
        parts.dispatch(key(0x11, false));
        assert!(parts.log.take().is_empty());
    }

    #[test]
    fn the_hotkeys_fire_again_once_the_recording_ends() {
        // Ctrl+Space is the hotkey of stopSounds. While a session records, the keys are
        // its own; once the session is over, the same keys run the hotkey again.
        let mut settings = SettingsData::default();
        settings
            .quick_action_keys
            .insert(ActionName::StopSounds, vec![29, 57]);
        let parts = Parts::start(&settings);

        // The session is over by itself once every key of the recording has come back up.
        parts.recorder.start();
        parts.dispatch(key(0x11, true));
        parts.dispatch(key(0x20, true));
        parts.dispatch(key(0x20, false));
        parts.dispatch(key(0x11, false));
        assert_eq!(
            parts.log.take(),
            [
                "recorded [29]",
                "recorded [29, 57]",
                "recorded [29, 57] (done)"
            ]
        );
        parts.dispatch(key(0x11, true));
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["action StopSounds"]);
        parts.dispatch(key(0x20, false));
        parts.dispatch(key(0x11, false));
        assert!(parts.log.take().is_empty());

        // A session whose keys are still down survives an id that is not its own, and
        // ends with its keys all the same.
        parts.recorder.start();
        parts.dispatch(key(0x11, true));
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["recorded [29]", "recorded [29, 57]"]);
        parts.recorder.stop("no such session");
        parts.dispatch(key(0x20, false));
        parts.dispatch(key(0x11, false));
        assert_eq!(parts.log.take(), ["recorded [29, 57] (done)"]);

        // Ended by its own id with the keys still down, what comes up is no hotkey's to
        // run — the press was the recording's — and the next press is.
        let session = parts.recorder.start();
        parts.dispatch(key(0x11, true));
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["recorded [29]", "recorded [29, 57]"]);
        parts.recorder.stop(&session);
        assert_eq!(parts.log.take(), [format!("recording {session} given up")]);
        parts.dispatch(key(0x20, false));
        parts.dispatch(key(0x11, false));
        assert!(parts.log.take().is_empty());
        parts.dispatch(key(0x11, true));
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["action StopSounds"]);
        parts.dispatch(key(0x20, false));
        parts.dispatch(key(0x11, false));
        assert!(parts.log.take().is_empty());

        // The same for a session that ends without its id.
        let session = parts.recorder.start();
        parts.dispatch(key(0x11, true));
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["recorded [29]", "recorded [29, 57]"]);
        parts.recorder.stop_all();
        assert_eq!(parts.log.take(), [format!("recording {session} given up")]);
        parts.dispatch(key(0x20, false));
        parts.dispatch(key(0x11, false));
        assert!(parts.log.take().is_empty());
        parts.dispatch(key(0x11, true));
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["action StopSounds"]);
        parts.dispatch(key(0x20, false));
        parts.dispatch(key(0x11, false));
        assert!(parts.log.take().is_empty());
    }

    #[test]
    fn both_release_settings_record_the_same_keys_the_same_way() {
        // `processKeysOnRelease` decides when the hotkeys fire, not what a recording
        // session hears: it is fed on the way down and on the way up all the same, and the
        // session ends with the keys in either setting.
        for process_keys_on_release in [false, true] {
            let settings = SettingsData {
                process_keys_on_release,
                ..SettingsData::default()
            };
            let parts = Parts::start(&settings);
            parts.recorder.start();

            parts.dispatch(key(0x11, true)); // Ctrl goes down
            parts.dispatch(key(0x20, true)); // Space goes down
            assert_eq!(
                parts.log.take(),
                ["recorded [29]", "recorded [29, 57]"],
                "processKeysOnRelease = {process_keys_on_release}"
            );

            // Space comes up first, and Ctrl ends the recording.
            parts.dispatch(key(0x20, false));
            parts.dispatch(key(0x11, false));
            assert_eq!(
                parts.log.take(),
                ["recorded [29, 57] (done)"],
                "processKeysOnRelease = {process_keys_on_release}"
            );

            // The session is over by itself: the keys that follow are recorded no more.
            parts.dispatch(key(0x11, true));
            parts.dispatch(key(0x20, true));
            parts.dispatch(key(0x20, false));
            parts.dispatch(key(0x11, false));
            assert!(
                parts.log.take().is_empty(),
                "processKeysOnRelease = {process_keys_on_release}"
            );
        }
    }

    #[test]
    fn a_press_and_its_release_end_the_session_by_themselves() {
        // A recorder left open behind a window that is gone: no stop is coming, and the
        // session ends with the keys.
        let mut settings = SettingsData::default();
        settings
            .quick_action_keys
            .insert(ActionName::StopSounds, vec![57]);
        let parts = Parts::start(&settings);
        parts.recorder.start();

        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["recorded [57]"]);

        parts.dispatch(key(0x20, false));
        assert_eq!(parts.log.take(), ["recorded [57] (done)"]);

        // The session is over by itself: what is pressed next is no one's but the
        // hotkeys'.
        parts.dispatch(key(0x20, true));
        parts.dispatch(key(0x20, false));
        assert_eq!(parts.log.take(), ["action StopSounds"]);
    }

    #[test]
    fn the_auto_repeat_of_a_held_key_reports_nothing_new() {
        let parts = Parts::start(&SettingsData::default());
        parts.recorder.start();

        // Held down, the key keeps sending keydowns: the first press was the report, and
        // none of the repeats ends the session early.
        parts.dispatch(key(0x20, true));
        parts.dispatch(key(0x20, true));
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["recorded [57]"]);

        parts.dispatch(key(0x20, false));
        assert_eq!(parts.log.take(), ["recorded [57] (done)"]);
    }

    #[test]
    fn a_key_held_before_the_recording_started_ends_no_session() {
        let parts = Parts::start(&SettingsData::default());

        // Ctrl is down before the session starts.
        parts.dispatch(key(0x11, true));
        parts.recorder.start();

        // It comes up without the session ever having seen a press: no empty combination
        // is reported, and the session stays open for the press that follows.
        parts.dispatch(key(0x11, false));
        assert!(parts.log.take().is_empty());

        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["recorded [57]"]);
        parts.dispatch(key(0x20, false));
        assert_eq!(parts.log.take(), ["recorded [57] (done)"]);
    }

    #[test]
    fn on_release_a_key_released_after_the_recording_ends_is_no_hotkey() {
        let mut settings = SettingsData {
            process_keys_on_release: true,
            ..SettingsData::default()
        };
        settings
            .quick_action_keys
            .insert(ActionName::StopSounds, vec![57]);
        let parts = Parts::start(&settings);

        // The key goes down under the recorder — and is recorded — and the session ends
        // before it comes up: the release is the end of what was recorded, not a hotkey.
        let session = parts.recorder.start();
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["recorded [57]"]);
        parts.recorder.stop(&session);
        assert_eq!(parts.log.take(), [format!("recording {session} given up")]);
        parts.dispatch(key(0x20, false));
        assert!(parts.log.take().is_empty());

        // Pressed again with no session, the key is a hotkey again.
        parts.dispatch(key(0x20, true));
        assert!(parts.log.take().is_empty());
        parts.dispatch(key(0x20, false));
        assert_eq!(parts.log.take(), ["action StopSounds"]);
    }

    #[test]
    fn a_key_whose_release_was_missed_under_the_recorder_does_not_swallow_the_next_hotkey() {
        // Space is the hotkey of stopSounds. The reconciler says whether F1 is down.
        static F1_DOWN: AtomicBool = AtomicBool::new(false);
        let mut settings = SettingsData::default();
        settings
            .quick_action_keys
            .insert(ActionName::StopSounds, vec![57]);
        let log = Arc::new(Log::default());
        let parts = Parts {
            tracker: Arc::new(Mutex::new(KeyTracker::with_reconciler(
                settings.process_keys_on_release,
                |_| F1_DOWN.load(Ordering::SeqCst),
            ))),
            recorder: Arc::new(KeyRecorder::new(log.clone())),
            handler: Arc::new(HotkeyHandler::new(log.clone(), &settings, &[])),
            text_input_active: Arc::new(AtomicBool::new(false)),
            log,
        };

        // F1 goes down while the recorder runs, and its session ends with F1 still held.
        F1_DOWN.store(true, Ordering::SeqCst);
        let session = parts.recorder.start();
        parts.dispatch(key(0x70, true));
        assert_eq!(parts.log.take(), ["recorded [59]"]);
        parts.recorder.stop(&session);
        assert_eq!(parts.log.take(), [format!("recording {session} given up")]);

        // F1 comes up unseen: no key-up reaches the hook, so the tracker only learns of it
        // when Space goes down. The press of Space is no one's but its own: a hotkey at once.
        F1_DOWN.store(false, Ordering::SeqCst);
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["action StopSounds"]);

        // And again on the next press.
        parts.dispatch(key(0x20, false));
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["action StopSounds"]);
    }

    #[test]
    fn on_release_a_key_released_after_every_recording_ends_is_no_hotkey() {
        let mut settings = SettingsData {
            process_keys_on_release: true,
            ..SettingsData::default()
        };
        settings
            .quick_action_keys
            .insert(ActionName::StopSounds, vec![57]);
        let parts = Parts::start(&settings);

        let session = parts.recorder.start();
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["recorded [57]"]);
        parts.recorder.stop_all();
        assert_eq!(parts.log.take(), [format!("recording {session} given up")]);
        parts.dispatch(key(0x20, false));
        assert!(parts.log.take().is_empty());
    }

    #[test]
    fn escape_gives_the_recording_up_whatever_the_release_order() {
        // Shift is held, Escape goes down under it, and the keys come up in either order. The
        // session is given up as Escape goes down — keeping nothing, and reporting it once —
        // the keys that come up after are no hotkey's, and the next press is a hotkey again.
        for process_keys_on_release in [false, true] {
            let mut settings = SettingsData {
                process_keys_on_release,
                ..SettingsData::default()
            };
            // Escape on its own is the hotkey of stopSounds: a profile may well bind it.
            settings
                .quick_action_keys
                .insert(ActionName::StopSounds, vec![1]);
            let parts = Parts::start(&settings);

            for shift_up_first in [true, false] {
                let how = format!(
                    "processKeysOnRelease = {process_keys_on_release}, Shift up first = {shift_up_first}"
                );
                let session = parts.recorder.start();
                parts.dispatch(key(0x10, true)); // Shift goes down
                assert_eq!(parts.log.take(), ["recorded [42]"], "{how}");
                parts.dispatch(key(0x1B, true)); // Escape goes down: the session is given up
                assert_eq!(
                    parts.log.take(),
                    [format!("recording {session} given up")],
                    "{how}"
                );
                assert!(!parts.recorder.is_active(), "{how}");

                // The keys come up, Shift first or Escape first: neither is a hotkey.
                let ups = if shift_up_first {
                    [0x10, 0x1B]
                } else {
                    [0x1B, 0x10]
                };
                for vk in ups {
                    parts.dispatch(key(vk, false));
                }
                assert!(parts.log.take().is_empty(), "{how}");

                // The next press is a hotkey again.
                parts.dispatch(key(0x1B, true));
                parts.dispatch(key(0x1B, false));
                assert_eq!(parts.log.take(), ["action StopSounds"], "{how}");
            }
        }
    }

    #[test]
    fn a_key_that_goes_down_after_the_escape_is_no_hotkey_either() {
        // Escape gives the session up, and Shift goes down before Escape comes up: the press
        // began under the session, so nothing of it is a hotkey, and nothing of it stays.
        let mut settings = SettingsData::default();
        settings
            .quick_action_keys
            .insert(ActionName::StopSounds, vec![42]);
        let parts = Parts::start(&settings);

        let session = parts.recorder.start();
        parts.dispatch(key(0x1B, true)); // Escape goes down: the session is given up
        assert_eq!(parts.log.take(), [format!("recording {session} given up")]);
        parts.dispatch(key(0x10, true)); // Shift goes down, Escape still held
        parts.dispatch(key(0x1B, false));
        parts.dispatch(key(0x10, false));
        assert!(parts.log.take().is_empty(), "the press was the recording's");

        parts.dispatch(key(0x10, true));
        parts.dispatch(key(0x10, false));
        assert_eq!(parts.log.take(), ["action StopSounds"]);
    }

    #[test]
    fn an_escape_held_before_the_session_gives_up_nothing() {
        // Escape is down when the session starts, as when the recorder is clicked with the key
        // held: its repeats cancel nothing, its release ends nothing, and the session is
        // there for the press that follows.
        let parts = Parts::start(&SettingsData::default());
        parts.dispatch(key(0x1B, true));
        parts.recorder.start();

        parts.dispatch(key(0x1B, true));
        assert!(
            parts.log.take().is_empty(),
            "the repeat of a held Escape is no press"
        );
        parts.dispatch(key(0x1B, false));
        assert!(
            parts.log.take().is_empty(),
            "the release of a key held before the session"
        );
        assert!(parts.recorder.is_active());

        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["recorded [57]"]);
        parts.dispatch(key(0x20, false));
        assert_eq!(parts.log.take(), ["recorded [57] (done)"]);
    }

    #[test]
    fn an_escape_outside_a_recording_is_a_key_like_any_other() {
        // A profile that bound Escape keeps it: with no session running, the key sets its
        // hotkey off; while a text field has the keys, it is the field's, as any key.
        let mut settings = SettingsData::default();
        settings
            .quick_action_keys
            .insert(ActionName::StopSounds, vec![1]);
        let parts = Parts::start(&settings);

        parts.dispatch(key(0x1B, true));
        parts.dispatch(key(0x1B, false));
        assert_eq!(parts.log.take(), ["action StopSounds"]);

        parts.set_text_input_active(true);
        parts.dispatch(key(0x1B, true));
        parts.dispatch(key(0x1B, false));
        assert!(parts.log.take().is_empty());
    }

    #[test]
    fn a_numpad_key_that_comes_up_under_its_other_self_ends_the_recording() {
        // Numpad 1 is held under a session, Num Lock is switched under it, and the key comes
        // up as End: the session ends with what went down, and the hotkeys are back.
        for process_keys_on_release in [false, true] {
            let mut settings = SettingsData {
                process_keys_on_release,
                ..SettingsData::default()
            };
            settings
                .quick_action_keys
                .insert(ActionName::StopSounds, vec![79]);
            let parts = Parts::start(&settings);
            let how = format!("processKeysOnRelease = {process_keys_on_release}");

            parts.recorder.start();
            parts.dispatch(key(0x61, true)); // Numpad 1 goes down, Num Lock on
            assert_eq!(parts.log.take(), ["recorded [79]"], "{how}");
            parts.dispatch(key(0x90, true)); // Num Lock goes down
            parts.dispatch(key(0x90, false)); // and comes up
            assert_eq!(parts.log.take(), ["recorded [79, 69]"], "{how}");
            // The key comes up as End, which is Numpad 1 with Num Lock off.
            parts.dispatch(key(0x23, false));
            assert_eq!(parts.log.take(), ["recorded [79, 69] (done)"], "{how}");
            assert!(
                !parts.recorder.is_active(),
                "the keys are no session's anymore: {how}"
            );

            // Numpad 1 is the hotkey again.
            parts.dispatch(key(0x61, true));
            parts.dispatch(key(0x61, false));
            assert_eq!(parts.log.take(), ["action StopSounds"], "{how}");
        }
    }

    #[test]
    fn a_numpad_key_that_went_down_as_end_comes_up_as_numpad_1_all_the_same() {
        // The other way round: with Num Lock off the key goes down as End; Num Lock is
        // switched on under it, and it comes up as Numpad 1. The session ends with what went
        // down.
        let mut settings = SettingsData::default();
        settings
            .quick_action_keys
            .insert(ActionName::StopSounds, vec![61007]);
        let parts = Parts::start(&settings);

        parts.recorder.start();
        parts.dispatch(key(0x23, true)); // End goes down: Numpad 1 with Num Lock off
        assert_eq!(parts.log.take(), ["recorded [61007]"]);
        parts.dispatch(key(0x90, true)); // Num Lock goes down
        assert_eq!(parts.log.take(), ["recorded [61007, 69]"]);
        parts.dispatch(key(0x90, false)); // and comes up
        parts.dispatch(key(0x61, false)); // ...and the key comes up as Numpad 1
        assert_eq!(parts.log.take(), ["recorded [61007, 69] (done)"]);

        // End is the hotkey it is bound as.
        parts.dispatch(key(0x23, true));
        parts.dispatch(key(0x23, false));
        assert_eq!(parts.log.take(), ["action StopSounds"]);
    }

    #[test]
    fn records_numpad_enter_and_right_modifiers() {
        // Right Ctrl + Right Shift is the hotkey of stopSounds. The keys go down by the
        // virtual-key codes and extended flags the low-level hook reports: the right ones
        // record under their own codes, and Numpad Enter apart from Return.
        let mut settings = SettingsData::default();
        settings
            .quick_action_keys
            .insert(ActionName::StopSounds, vec![3613, 54]);
        let parts = Parts::start(&settings);

        parts.recorder.start();
        parts.dispatch(key(0xA2, true)); // Left Control goes down
        parts.dispatch(key_extended(0xA3, true)); // Right Control goes down
        parts.dispatch(key_extended(0x0D, true)); // Numpad Enter goes down
        parts.dispatch(key(0xA1, true)); // Right Shift goes down
        parts.dispatch(key_extended(0xA5, true)); // Right Alt goes down
        assert_eq!(
            parts.log.take(),
            [
                "recorded [29]",
                "recorded [29, 3613]",
                "recorded [29, 3613, 3612]",
                "recorded [29, 3613, 3612, 54]",
                "recorded [29, 3613, 3612, 54, 3640]",
            ]
        );

        // Every key comes up the way it went down, and the last one ends the session with
        // the whole combination.
        parts.dispatch(key(0xA2, false));
        parts.dispatch(key_extended(0xA5, false));
        parts.dispatch(key_extended(0x0D, false));
        parts.dispatch(key(0xA1, false));
        parts.dispatch(key_extended(0xA3, false));
        assert_eq!(
            parts.log.take(),
            ["recorded [29, 3613, 3612, 54, 3640] (done)"]
        );

        // The session is over: Right Ctrl + Right Shift is the hotkey it is bound as, and
        // the extended keys of it are no other key's.
        parts.dispatch(key_extended(0xA3, true));
        parts.dispatch(key(0xA1, true));
        assert_eq!(parts.log.take(), ["action StopSounds"]);
        parts.dispatch(key(0xA1, false));
        parts.dispatch(key_extended(0xA3, false));
        assert!(parts.log.take().is_empty());
    }

    #[test]
    fn cancel_with_held_modifiers_fires_no_hotkey_on_release() {
        // Ctrl+Space is the hotkey of stopSounds. Escape goes down while both are held under
        // a session: the session is given up, and the keys coming up after — completing the
        // combination on release, even — set nothing off. The next press is the hotkey again.
        for process_keys_on_release in [false, true] {
            let mut settings = SettingsData {
                process_keys_on_release,
                ..SettingsData::default()
            };
            settings
                .quick_action_keys
                .insert(ActionName::StopSounds, vec![29, 57]);
            let parts = Parts::start(&settings);
            let how = format!("processKeysOnRelease = {process_keys_on_release}");

            let session = parts.recorder.start();
            parts.dispatch(key(0x11, true)); // Ctrl goes down
            parts.dispatch(key(0x20, true)); // Space goes down
            assert_eq!(
                parts.log.take(),
                ["recorded [29]", "recorded [29, 57]"],
                "{how}"
            );

            // Escape goes down: the session is given up with the keys still held.
            parts.dispatch(key(0x1B, true));
            assert_eq!(
                parts.log.take(),
                [format!("recording {session} given up")],
                "{how}"
            );

            // The keys come up after the cancel: in the release mode the first of them
            // completes the combination for the hotkeys, and it is still no hotkey of
            // theirs — the press was the recording's.
            parts.dispatch(key(0x20, false));
            parts.dispatch(key(0x11, false));
            parts.dispatch(key(0x1B, false));
            assert!(parts.log.take().is_empty(), "{how}");

            // The next press is the hotkey again.
            parts.dispatch(key(0x11, true));
            parts.dispatch(key(0x20, true));
            parts.dispatch(key(0x20, false));
            parts.dispatch(key(0x11, false));
            assert_eq!(parts.log.take(), ["action StopSounds"], "{how}");
            assert!(parts.log.take().is_empty(), "{how}");
        }
    }

    #[test]
    fn a_session_that_starts_over_a_running_one_gives_it_up_once() {
        let parts = Parts::start(&SettingsData::default());
        let first = parts.recorder.start();
        parts.dispatch(key(0x11, true));
        assert_eq!(parts.log.take(), ["recorded [29]"]);

        // The next session replaces the first, which reports itself as given up exactly once:
        // its id ending nothing anymore, its key coming up saying nothing more.
        parts.recorder.start();
        assert_eq!(parts.log.take(), [format!("recording {first} given up")]);
        parts.recorder.stop(&first);
        parts.dispatch(key(0x11, false));
        assert!(parts.log.take().is_empty());

        // The session that runs records the keys that follow.
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["recorded [57]"]);
        parts.dispatch(key(0x20, false));
        assert_eq!(parts.log.take(), ["recorded [57] (done)"]);
    }

    #[test]
    fn a_window_that_loses_the_focus_gives_the_session_up_once() {
        // Space is the hotkey of stopSounds.
        let mut settings = SettingsData::default();
        settings
            .quick_action_keys
            .insert(ActionName::StopSounds, vec![57]);
        let parts = Parts::start(&settings);
        let session = parts.recorder.start();
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["recorded [57]"]);

        // The window loses the focus with the key down: the session is given up — once,
        // however its end is asked for after — and the key that comes up is no hotkey's.
        parts.recorder.stop_all();
        parts.recorder.stop_all();
        parts.recorder.stop(&session);
        assert_eq!(parts.log.take(), [format!("recording {session} given up")]);
        parts.dispatch(key(0x20, false));
        assert!(parts.log.take().is_empty());

        // The next press is the hotkey again.
        parts.dispatch(key(0x20, true));
        parts.dispatch(key(0x20, false));
        assert_eq!(parts.log.take(), ["action StopSounds"]);
    }

    #[test]
    fn a_text_field_with_the_focus_takes_the_keys_until_it_is_left() {
        // Space is the hotkey of stopSounds.
        let mut settings = SettingsData::default();
        settings
            .quick_action_keys
            .insert(ActionName::StopSounds, vec![57]);
        let parts = Parts::start(&settings);

        // A text field has the focus: the press sets nothing off, and neither does its release.
        parts.set_text_input_active(true);
        parts.dispatch(key(0x20, true));
        parts.dispatch(key(0x20, false));
        assert!(parts.log.take().is_empty());

        // A press that started in the field is ignored on release even when the field was left
        // before the key came up.
        parts.dispatch(key(0x20, true));
        parts.set_text_input_active(false);
        parts.dispatch(key(0x20, false));
        assert!(parts.log.take().is_empty());

        // And the next press is a hotkey again.
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["action StopSounds"]);
        parts.dispatch(key(0x20, false));
        assert!(parts.log.take().is_empty());
    }

    #[test]
    fn a_text_field_takes_the_keys_when_they_fire_on_release_too() {
        let mut settings = SettingsData {
            process_keys_on_release: true,
            ..SettingsData::default()
        };
        settings
            .quick_action_keys
            .insert(ActionName::StopSounds, vec![57]);
        let parts = Parts::start(&settings);

        // In this mode the release is what completes the combination, and while the field has
        // the focus it completes nothing.
        parts.set_text_input_active(true);
        parts.dispatch(key(0x20, true));
        parts.dispatch(key(0x20, false));
        assert!(parts.log.take().is_empty());

        parts.set_text_input_active(false);
        parts.dispatch(key(0x20, true));
        parts.dispatch(key(0x20, false));
        assert_eq!(parts.log.take(), ["action StopSounds"]);
    }

    #[test]
    fn text_input_leaves_the_keybinds_toggle_alone() {
        // Space is the hotkey of stopSounds, and the hotkeys are off by hand.
        let mut settings = SettingsData::default();
        settings
            .quick_action_keys
            .insert(ActionName::StopSounds, vec![57]);
        settings
            .quick_action_states
            .insert(ActionName::ToggleKeybinds, false);
        let parts = Parts::start(&settings);

        // Typing or not, what was turned off by hand stays off, and the flag going down brings
        // nothing back.
        parts.set_text_input_active(true);
        parts.dispatch(key(0x20, true));
        parts.dispatch(key(0x20, false));
        parts.set_text_input_active(false);
        parts.dispatch(key(0x20, true));
        parts.dispatch(key(0x20, false));
        assert!(parts.log.take().is_empty());
    }

    #[test]
    fn a_text_field_keeps_the_keys_that_type_off_the_hotkeys() {
        // A, Shift+A and Ctrl+C are the hotkeys of three quick actions; while a text field
        // has the focus, none of them goes off, in either release setting.
        for process_keys_on_release in [false, true] {
            let mut settings = SettingsData {
                process_keys_on_release,
                ..SettingsData::default()
            };
            settings
                .quick_action_keys
                .insert(ActionName::StopSounds, vec![30]); // A
            settings
                .quick_action_keys
                .insert(ActionName::PlayRandomSound, vec![42, 30]); // Shift+A
            settings
                .quick_action_keys
                .insert(ActionName::ToggleSoundOverlap, vec![29, 46]); // Ctrl+C
            let parts = Parts::start(&settings);
            let how = format!("processKeysOnRelease = {process_keys_on_release}");

            parts.set_text_input_active(true);
            let cases: [(&[u32], &str); 3] = [
                (&[b'A' as u32], "A"),
                (&[0x10, b'A' as u32], "Shift+A"),
                (&[0x11, b'C' as u32], "Ctrl+C"),
            ];
            for (keys, what) in cases {
                for &vk in keys {
                    parts.dispatch(key(vk, true)); // the keys go down
                }
                for &vk in keys {
                    parts.dispatch(key(vk, false)); // and come up
                }
                assert!(
                    parts.log.take().is_empty(),
                    "{what} is the field's while it has the focus: {how}"
                );
            }
        }
    }

    #[test]
    fn a_text_field_leaves_the_function_keys_to_the_hotkeys() {
        // F6, F9 and Shift+F9 are the hotkeys of three quick actions; while a text field has
        // the focus, they still go off — the field takes the keys that type only — in either
        // release setting.
        for process_keys_on_release in [false, true] {
            let mut settings = SettingsData {
                process_keys_on_release,
                ..SettingsData::default()
            };
            settings
                .quick_action_keys
                .insert(ActionName::StopSounds, vec![64]); // F6
            settings
                .quick_action_keys
                .insert(ActionName::PlayRandomSound, vec![67]); // F9
            settings
                .quick_action_keys
                .insert(ActionName::ToggleSoundLooping, vec![42, 67]); // Shift+F9
            let parts = Parts::start(&settings);
            let how = format!("processKeysOnRelease = {process_keys_on_release}");

            parts.set_text_input_active(true);

            parts.dispatch(key(0x75, true)); // F6 goes down
            parts.dispatch(key(0x75, false)); // and comes up
            assert_eq!(parts.log.take(), ["action StopSounds"], "{how}");

            parts.dispatch(key(0x78, true)); // F9 goes down
            parts.dispatch(key(0x78, false)); // and comes up
            assert_eq!(parts.log.take(), ["action PlayRandomSound"], "{how}");

            // Shift held into the field, and F9 with it: the press is the hotkeys', not the
            // field's, whatever key comes up first.
            for f9_up_first in [true, false] {
                parts.dispatch(key(0x10, true)); // Shift goes down
                parts.dispatch(key(0x78, true)); // F9 goes down
                let ups: [u32; 2] = if f9_up_first {
                    [0x78, 0x10]
                } else {
                    [0x10, 0x78]
                };
                for vk in ups {
                    parts.dispatch(key(vk, false));
                }
                assert_eq!(
                    parts.log.take(),
                    ["action ToggleSoundLooping"],
                    "Shift+F9 with F9 up first = {f9_up_first}: {how}"
                );
            }
        }
    }

    #[test]
    fn a_recording_session_takes_the_function_keys_too() {
        // F6, F9 and Shift+F9 are the hotkeys of three quick actions; while a session
        // records, they are its keys like any other's, and the hotkeys are back once it is
        // over.
        for process_keys_on_release in [false, true] {
            let mut settings = SettingsData {
                process_keys_on_release,
                ..SettingsData::default()
            };
            settings
                .quick_action_keys
                .insert(ActionName::StopSounds, vec![64]); // F6
            settings
                .quick_action_keys
                .insert(ActionName::PlayRandomSound, vec![67]); // F9
            settings
                .quick_action_keys
                .insert(ActionName::ToggleSoundLooping, vec![42, 67]); // Shift+F9
            let parts = Parts::start(&settings);
            let how = format!("processKeysOnRelease = {process_keys_on_release}");

            // F6 goes down under a session and comes back up, which ends it by itself.
            parts.recorder.start();
            parts.dispatch(key(0x75, true));
            parts.dispatch(key(0x75, false));
            assert_eq!(
                parts.log.take(),
                ["recorded [64]", "recorded [64] (done)"],
                "{how}"
            );

            parts.recorder.start();
            parts.dispatch(key(0x78, true));
            parts.dispatch(key(0x78, false));
            assert_eq!(
                parts.log.take(),
                ["recorded [67]", "recorded [67] (done)"],
                "{how}"
            );

            // Shift+F9 goes down under a session: every part of the press is the session's,
            // and nothing of it is a hotkey.
            parts.recorder.start();
            parts.dispatch(key(0x10, true)); // Shift goes down
            parts.dispatch(key(0x78, true)); // F9 goes down
            parts.dispatch(key(0x78, false));
            parts.dispatch(key(0x10, false));
            assert_eq!(
                parts.log.take(),
                [
                    "recorded [42]",
                    "recorded [42, 67]",
                    "recorded [42, 67] (done)"
                ],
                "{how}"
            );
            assert!(!parts.recorder.is_active(), "{how}");

            // The session is over: F9 is a hotkey again.
            parts.dispatch(key(0x78, true));
            parts.dispatch(key(0x78, false));
            assert_eq!(parts.log.take(), ["action PlayRandomSound"], "{how}");
        }
    }

    #[test]
    fn the_input_engine_is_usable_as_an_input_backend() {
        let _one_at_a_time = hook::one_hook_at_a_time();
        let log = Arc::new(Log::default());
        let handler = Arc::new(HotkeyHandler::new(
            log.clone(),
            &SettingsData::default(),
            &[],
        ));
        let mut input = Win32Input::new(handler, log.clone(), &SettingsData::default())
            .expect("the keyboard hook starts");
        // The playback engine holds the port as `dyn` and shares it across threads.
        fn wire(_: &dyn InputBackend) {}
        fn is_send_sync<T: Send + Sync>() {}
        wire(&input);
        is_send_sync::<Win32Input>();

        // Recording sessions live on the input engine itself, hook or no hook: here the hook
        // is the one that reports their keys, and a session reports when it is given up.
        let session = input.start_recording().expect("a session starts");
        assert!(session.hook_available);
        input.stop_recording(&session.session_id);
        assert_eq!(
            log.take(),
            [format!("recording {} given up", session.session_id)],
            "the session reports that it was given up"
        );
        input.release_ptt("no such hold");
        input.set_process_keys_on_release(true);
        input.set_text_input_active(true);
        assert!(input.text_input_active.load(Ordering::Acquire));
        input.set_text_input_active(false);
        assert!(!input.text_input_active.load(Ordering::Acquire));
        assert!(log.take().is_empty());

        // Stopping is the end of the hook, and stopping again is nothing.
        input.stop();
        drop(input);
        assert!(log.take().is_empty());
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn without_win32_no_key_goes_down() {
        let _one_at_a_time = hook::one_hook_at_a_time();
        let log = Arc::new(Log::default());
        let handler = Arc::new(HotkeyHandler::new(
            log.clone(),
            &SettingsData::default(),
            &[],
        ));
        let input = Win32Input::new(handler, log, &SettingsData::default())
            .expect("the hook is a no-op here");

        assert!(input.hold_ptt(&[29]).is_err(), "there is no SendInput");
    }
}
