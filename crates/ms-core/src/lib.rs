//! `ms-core`: the data models, their JSON formats, the errors and the port traits that every
//! other crate of the SoundHotkeys workspace builds on.
//!
//! The crate has no behavior of its own and depends on nothing of the application: it fixes
//! the contract between the storage layer (`ms-library`), the playback engine (`ms-playback`),
//! the audio engine (`ms-audio`), the input engine (`ms-input`) and the UI.
//!
//! * [`models`]: the data and its JSON formats, compatible with the files of
//!   `Mega-Soundboard-fork` 2.0.
//! * [`playback`]: what a launch is made of, and what the audio engine reports about it.
//! * [`ports`]: [`AudioBackend`](ports::AudioBackend), [`InputBackend`](ports::InputBackend)
//!   and [`EventSink`](ports::EventSink), the [`AppEvent`](ports::AppEvent)s they raise and
//!   [`CoreError`](ports::CoreError).
//! * [`keys`]: the saved hotkey keycodes against the Win32 virtual-key codes.

pub mod keys;
pub mod models;
pub mod playback;
pub mod ports;
