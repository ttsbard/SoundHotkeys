//! The tests of the fork, ported: every check of `tests/groupProgress.test.js` and of
//! `tests/playbackLaunch.test.js` of `Mega-Soundboard-fork` is a test here, under the name it
//! has there. The harness they run on is [`crate::test_support`].
//!
//! What the two files check that is not the playback engine's is left out and named in the
//! module of the file it belongs to.

mod group_progress;
mod playback_launch;
