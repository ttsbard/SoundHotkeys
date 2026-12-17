//! `ms-library`: the storage layer — what the application finds again after a restart, and
//! what it does with the files of its sounds.
//!
//! The crate depends on nothing of the application but `ms-core`:
//!
//! * [`persistence`]: the primitives every JSON file is saved with, a global write lock and an
//!   atomic temp-file write/replace (ported from `app-tts-v2`).
//! * [`storage`]: `Settings.json`, `Soundboards.json` and `PlaybackState.json` under
//!   `<app data>/MegaSoundboard`, read and written the way `dataAccess.ts` does, with the
//!   migration of the files of versions before uuids.
//! * [`importer`]: moving sound files into the sounds location without ever replacing one
//!   (`sound.mp3` becomes `sound (1).mp3`), across devices too, with a batch that survives a
//!   file which cannot be moved. `<app data>/MegaSoundboard/Sounds` is the location of default.
//! * [`package`]: `.mspkg` packages, a soundboard together with the files of its sounds in a
//!   zip archive.
//! * [`watcher`]: a soundboard kept in line with its linked folder, through `notify` and a
//!   debounce of this crate's own.

pub mod importer;
pub mod package;
pub mod persistence;
pub mod storage;
pub mod watcher;

pub mod paths;
mod tree;

#[cfg(test)]
mod test_support;
