//! The hotkeys: what the keyboard hook sets off, and the input engine behind it.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use ms_core::models::{ActionName, KeyRecordingSession, SettingsData, SoundboardData};
use ms_core::ports::{CoreError, EventSink, InputBackend};
use ms_input::{HotkeyHandler, HotkeyTarget, Win32Input};

use crate::events::{ChannelSink, Message};
use crate::state::{toggle_event, App, HotkeyControl, InputControl, InputEngine};

/// What the hotkeys set off. Everything runs on the core thread, so the dispatcher of the
/// hook is never kept waiting, with one exception: the toggles.
pub struct HotkeyBridge {
    app: Arc<App>,
    handler: OnceLock<Arc<HotkeyHandler>>,
}

impl HotkeyBridge {
    fn new(app: &Arc<App>) -> Self {
        Self {
            app: Arc::clone(app),
            handler: OnceLock::new(),
        }
    }

    /// The dispatcher that reads the hotkeys off the settings: it is told of a toggle at once.
    fn bind(&self, handler: Arc<HotkeyHandler>) {
        let _ = self.handler.set(handler);
    }
}

impl HotkeyTarget for HotkeyBridge {
    fn run_quick_action(&self, action: ActionName) {
        match action {
            ActionName::StopSounds | ActionName::PlayRandomSound => {
                // A hotkey asks softly: what cannot play is not thrown at the user.
                self.app.post(move |core| {
                    let _ = core.run_quick_action(action, true);
                });
            }
            toggle => {
                // Flipped here and now, and handed to the dispatcher before this returns: the
                // soundboards and the sounds that follow in the same press have to see it.
                let mut on = false;
                let settings = self.app.change_settings(true, |settings| {
                    on = !settings.action_is_on(toggle);
                    settings.quick_action_states.insert(toggle, on);
                });
                if let Some(handler) = self.handler.get() {
                    handler.set_settings(&settings);
                }
                self.app
                    .send(Message::Event(Box::new(toggle_event(toggle, on))));
            }
        }
    }

    fn set_current_soundboard(&self, uuid: &str) {
        let uuid = uuid.to_owned();
        self.app.post(move |core| {
            if let Err(error) = core.set_current_soundboard(&uuid) {
                log::warn!("The hotkey could not select a soundboard: {error}");
            }
        });
    }

    fn play(&self, uuid: &str) {
        let uuid = uuid.to_owned();
        self.app.post(move |core| core.play(&uuid, true));
    }
}

/// The input engine behind a lock, as [`InputBackend`]: the playback engine holds it as
/// `dyn`, and the application stops the hook through the same lock at exit.
struct SharedInput(Arc<Mutex<Win32Input>>);

impl InputBackend for SharedInput {
    fn hold_ptt(&self, keys: &[u32]) -> Result<String, CoreError> {
        self.lock().hold_ptt(keys)
    }

    fn release_ptt(&self, handle: &str) {
        self.lock().release_ptt(handle);
    }

    fn start_recording(&self) -> Result<KeyRecordingSession, CoreError> {
        self.lock().start_recording()
    }

    fn stop_recording(&self, session_id: &str) {
        self.lock().stop_recording(session_id);
    }

    fn stop_all_recording(&self) {
        self.lock().stop_all_recording();
    }

    fn set_text_input_active(&self, active: bool) {
        self.lock().set_text_input_active(active);
    }
}

impl SharedInput {
    fn lock(&self) -> std::sync::MutexGuard<'_, Win32Input> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What the application asks of the input engine beyond the port.
struct Win32Control {
    input: Arc<Mutex<Win32Input>>,
    handler: Arc<HotkeyHandler>,
}

impl InputControl for Win32Control {
    fn update(&self, settings: &SettingsData, soundboards: &[SoundboardData]) {
        self.handler.set_settings(settings);
        self.handler.set_soundboards(soundboards);
        self.input
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_process_keys_on_release(settings.process_keys_on_release);
    }

    fn stop(&self) {
        self.input
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stop();
    }
}

/// Starts the keyboard hook on the soundboards as they are when the application starts. The
/// input engine for the playback engine is returned with what the application needs of it.
pub fn start(
    app: &Arc<App>,
    soundboards: &[SoundboardData],
) -> Result<(InputEngine, HotkeyControl), CoreError> {
    let settings = app.settings();
    let bridge = Arc::new(HotkeyBridge::new(app));
    let handler = Arc::new(HotkeyHandler::new(bridge.clone(), &settings, soundboards));
    bridge.bind(Arc::clone(&handler));

    let sink: Arc<dyn EventSink> = Arc::new(ChannelSink(app.channel()));
    let input = Arc::new(Mutex::new(Win32Input::new(
        handler.clone(),
        sink,
        &settings,
    )?));
    let control: HotkeyControl = Arc::new(Win32Control {
        input: Arc::clone(&input),
        handler,
    });
    Ok((Arc::new(SharedInput(input)), control))
}
