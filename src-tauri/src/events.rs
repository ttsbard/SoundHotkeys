//! The channel the events of the engines travel on, and what else travels on it.
//!
//! The engines (`ms-audio`, `ms-playback`, `ms-input`) are given a [`ChannelSink`] as their
//! [`EventSink`]: an event is put on the channel and the caller goes on, so no thread of them
//! ever waits for the window. The event loop (`event_loop.rs`) takes them off on the core
//! thread, which owns the playback engine.

use std::sync::mpsc::Sender;

use ms_core::ports::{AppEvent, EventSink};

use crate::state::Core;

/// The sender half of the channel: what the engines put their events on, and every thread its
/// requests for the core.
pub type CoreSender = Sender<Message>;

/// An [`EventSink`] that puts every event on the channel. Cloned into the engines.
#[derive(Clone)]
pub struct ChannelSink(pub CoreSender);

impl EventSink for ChannelSink {
    fn emit(&self, event: AppEvent) {
        // A closed channel means the event loop is gone, and with it the application.
        let _ = self.0.send(Message::Event(Box::new(event)));
    }
}

/// What travels to the core thread.
pub enum Message {
    /// An event of the engines, or one the application raised. Boxed: an event is large, and
    /// every other message on the channel is small.
    Event(Box<AppEvent>),
    /// Work for the core thread, which runs it with the soundboards and the engines to itself.
    Request(Box<dyn FnOnce(&mut Core) + Send>),
    /// The settings changed somewhere else: the engines are brought in line, the window is
    /// told, and the settings are saved when `save` is set.
    SettingsChanged { save: bool },
}

/// Puts work on the channel without waiting for its answer: what the hotkeys use, whose
/// dispatcher must never be kept waiting.
pub fn post(core: &CoreSender, work: impl FnOnce(&mut Core) + Send + 'static) {
    let _ = core.send(Message::Request(Box::new(work)));
}
