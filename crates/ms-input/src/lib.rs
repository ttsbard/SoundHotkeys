//! `ms-input`: the input engine — global hotkeys, key recording and the virtual push to talk.
//!
//! The crate is the port of `src/main/managers/keybindManager.ts` and
//! `src/main/keybindHandler.ts` of `Mega-Soundboard-fork` 2.0, on the Win32 keyboard hook of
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

use std::sync::{Arc, Mutex};

use ms_core::{
    models::SettingsData,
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
/// and when the event completes one, the recording session hears of it and, unless one runs,
/// the hotkeys too — `updateRecordingSessions` before `sendKeybindPressed`, as in the fork.
fn dispatch_key(
    tracker: &Mutex<KeyTracker>,
    recorder: &KeyRecorder,
    handler: &HotkeyHandler,
    key: RawKey,
) {
    let recording_active = recorder.is_active();
    let (pressed, owned_by_recording) =
        hook::lock_tracker(tracker).handle_with_recording(key, recording_active);
    let Some(combination) = pressed else {
        return;
    };
    // While a session records, the keys are its: no hotkey fires under the recorder. Nor does
    // the release of a press that was the recorder's, once the session has ended under it.
    if recorder.update(&combination) || recording_active || owned_by_recording {
        return;
    }
    handler.handle_keybind_pressed(&combination);
}

/// The input engine: the keyboard hook, what it sets off, and the push to talk. It implements
/// [`InputBackend`] for the playback engine.
pub struct Win32Input {
    tracker: Arc<Mutex<KeyTracker>>,
    recorder: Arc<KeyRecorder>,
    handler: Arc<HotkeyHandler>,
    ptt: VirtualPtt,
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
        let listener: hook::KeyListener = {
            let (tracker, recorder, handler) = (tracker.clone(), recorder.clone(), handler.clone());
            Box::new(move |key| dispatch_key(&tracker, &recorder, &handler, key))
        };
        let hook = hook::KeyboardHook::start(listener)?;
        Ok(Self {
            tracker,
            recorder,
            handler,
            ptt: VirtualPtt::new(),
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

    /// Ends the recording session, whichever it is: for a window that goes away before its
    /// recorder asks for its own session to end.
    pub fn stop_all_recording(&self) {
        self.recorder.stop_all();
    }

    /// Stops the keyboard hook and waits for its threads. Keys pressed from here on set nothing
    /// off; the push to talk keeps working. A hook that is stopped already is left alone.
    pub fn stop(&mut self) {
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

    fn start_recording(&self) -> Result<String, CoreError> {
        Ok(self.recorder.start())
    }

    fn stop_recording(&self, session_id: &str) {
        self.recorder.stop(session_id);
    }

    fn stop_all_recording(&self) {
        self.recorder.stop_all();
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
                AppEvent::KeyRecordingProgress(args) => {
                    self.push(format!("recorded {:?}", args.combination));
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
                log,
            }
        }

        /// What the dispatcher thread of the hook does with a key.
        fn dispatch(&self, key: RawKey) {
            dispatch_key(&self.tracker, &self.recorder, &self.handler, key);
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

        // A repeat of the key that is held, and the keys that come up, say nothing.
        parts.dispatch(key(0x20, true));
        parts.dispatch(key(0x20, false));
        parts.dispatch(key(0x11, false));
        assert!(parts.log.take().is_empty());

        // Ctrl pressed again is a combination of its own.
        parts.dispatch(key(0x11, true));
        assert_eq!(parts.log.take(), ["recorded [29]"]);
    }

    #[test]
    fn the_hotkeys_fire_again_once_the_recording_ends() {
        // Ctrl+Space is the hotkey of stopSounds.
        let mut settings = SettingsData::default();
        settings
            .quick_action_keys
            .insert(ActionName::StopSounds, vec![29, 57]);
        let parts = Parts::start(&settings);

        let session = parts.recorder.start();
        parts.dispatch(key(0x11, true));
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["recorded [29]", "recorded [29, 57]"]);
        parts.dispatch(key(0x20, false));
        parts.dispatch(key(0x11, false));
        assert!(parts.log.take().is_empty());

        // The session ends by an id that is not its own: still recorded.
        parts.recorder.stop("no such session");
        parts.dispatch(key(0x11, true));
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["recorded [29]", "recorded [29, 57]"]);
        parts.dispatch(key(0x20, false));
        parts.dispatch(key(0x11, false));
        assert!(parts.log.take().is_empty());

        // The session ended by its id: the combination is a hotkey again.
        parts.recorder.stop(&session);
        parts.dispatch(key(0x11, true));
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["action StopSounds"]);
        parts.dispatch(key(0x20, false));
        parts.dispatch(key(0x11, false));
        assert!(parts.log.take().is_empty());

        // The session ended without its id: the combination is a hotkey again.
        parts.recorder.start();
        parts.dispatch(key(0x11, true));
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["recorded [29]", "recorded [29, 57]"]);
        parts.dispatch(key(0x20, false));
        parts.dispatch(key(0x11, false));
        parts.recorder.stop_all();
        parts.dispatch(key(0x11, true));
        parts.dispatch(key(0x20, true));
        assert_eq!(parts.log.take(), ["action StopSounds"]);
    }

    #[test]
    fn on_release_the_sessions_wait_for_the_key_that_comes_up() {
        // `processKeysOnRelease`: nothing is reported until the first key comes up, and then
        // the combination is the one that was held right before.
        let settings = SettingsData {
            process_keys_on_release: true,
            ..SettingsData::default()
        };
        let parts = Parts::start(&settings);
        parts.recorder.start();

        parts.dispatch(key(0x11, true));
        parts.dispatch(key(0x20, true));
        assert!(parts.log.take().is_empty());

        parts.dispatch(key(0x11, false));
        assert_eq!(parts.log.take(), ["recorded [29, 57]"]);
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

        // The key goes down under the recorder, and the session ends before it comes up: the
        // release is the end of what was recorded, not a hotkey.
        let session = parts.recorder.start();
        parts.dispatch(key(0x20, true));
        parts.recorder.stop(&session);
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
            log,
        };

        // F1 goes down while the recorder runs, and its session ends with F1 still held.
        F1_DOWN.store(true, Ordering::SeqCst);
        let session = parts.recorder.start();
        parts.dispatch(key(0x70, true));
        assert_eq!(parts.log.take(), ["recorded [59]"]);
        parts.recorder.stop(&session);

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

        parts.recorder.start();
        parts.dispatch(key(0x20, true));
        parts.recorder.stop_all();
        parts.dispatch(key(0x20, false));
        assert!(parts.log.take().is_empty());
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

        // Recording sessions live on the input engine itself, hook or no hook.
        let session = input.start_recording().expect("a session starts");
        input.stop_recording(&session);
        input.release_ptt("no such hold");
        input.set_process_keys_on_release(true);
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
