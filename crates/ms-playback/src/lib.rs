//! `ms-playback`: the playback engine — what a launch of a sound or of a group plays, and
//! what it leaves behind.
//!
//! The crate is the port of `src/main/managers/audioManager.ts`, and of the progress logic of
//! `src/main/data/models/group.ts` and `src/main/data/playbackStateCache.ts`, of
//! `Mega-Soundboard-fork` 2.0. It depends on nothing of the application but `ms-core`: the
//! sounds are played by whatever implements
//! [`AudioBackend`](ms_core::ports::AudioBackend), push to talk is held through
//! [`InputBackend`](ms_core::ports::InputBackend), and everything that has to reach the UI
//! goes through [`EventSink`](ms_core::ports::EventSink). That keeps the crate independent of
//! the audio and input engines at compile time, and lets tests stand in plain fakes.
//!
//! * [`PlaybackEngine`] is the entry point: it launches, stops, takes the reports of the
//!   audio engine, and keeps the progress to save in `PlaybackState.json`.
//! * [`selector`] holds [`GroupSelector`], the progress of one group and how it picks what a
//!   launch plays: `Sequence`, `Shuffle` (a Fisher-Yates cycle without repeats), `Random`,
//!   `First` and `Combine`, nested groups included.
//! * [`random`] is where the random choices come from; tests script them.

mod engine;
mod manager;
pub mod random;
pub mod selector;
mod state;
mod tree;

#[cfg(test)]
mod contract;
#[cfg(test)]
mod reference;
#[cfg(test)]
mod test_support;

pub use engine::PlaybackEngine;
pub use random::{RandomSource, SystemRandom};
pub use selector::{EmptyGroup, GroupSelector, GROUP_EMPTY_MESSAGE};
