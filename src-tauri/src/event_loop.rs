//! The event loop: the thread that owns the core of the application, and routes what reaches
//! it.
//!
//! Every engine was given a [`ChannelSink`](crate::events::ChannelSink), and every thread that
//! changes something sends a [`Message`] on the same channel. The loop takes them one at a
//! time: an event is noted by the core and then sent to the window under its wire name, and
//! work is run with the core to itself.

use std::sync::mpsc::Receiver;
use std::sync::Arc;

use ms_core::models::SettingsData;
use ms_core::ports::AppEvent;
use serde_json::Value;

use crate::events::Message;
use crate::state::Core;

/// Where the event loop sends what it handled.
pub trait Ui: Send + Sync {
    /// Sends an event to the window, its payload on its own.
    fn emit(&self, name: &str, payload: Value);

    /// Brings the tray in line with the settings.
    fn refresh_tray(&self, settings: &SettingsData);
}

/// The thread of the core: runs until everyone who could send is gone.
pub fn run(mut core: Core, receiver: Receiver<Message>, ui: Arc<dyn Ui>) {
    while let Ok(message) = receiver.recv() {
        handle_message(&mut core, &*ui, message);
        // After any of it, when the playback progress moved on, it is saved.
        core.persist_progress();
    }
}

/// What becomes of one message on the core thread.
pub fn handle_message(core: &mut Core, ui: &dyn Ui, message: Message) {
    match message {
        Message::Event(event) => handle_event(core, ui, &event),
        Message::Request(work) => work(core),
        Message::SettingsChanged { save } => core.settings_changed(save),
    }
}

fn handle_event(core: &mut Core, ui: &dyn Ui, event: &AppEvent) {
    core.take_note_of(event);
    if matches!(
        event,
        AppEvent::KeybindsStateChanged(_) | AppEvent::SettingsChanged(_)
    ) {
        ui.refresh_tray(&core.settings());
    }
    ui.emit(event.name(), event.payload());
}
