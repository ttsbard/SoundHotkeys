//! Stream C: the polyphonic audio engine on `cpal` + `symphonia`: the audio backend of the
//! application, with two output devices, the mixer of active tracks, volume, loop and seek.
//!
//! * [`backend`]: [`AudioEngine`](backend::AudioEngine), the `AudioBackend` of `ms-core` on
//!   the devices of the machine, and the threads it runs on.
//! * [`mixer`]: the tracks of the launched copies, on the two devices.
//! * [`decoder`]: audio files to PCM, one packet at a time.
//! * [`resample`]: a file at the rate of its device.
//! * [`devices`]: the output devices, and their streams.
//!
//! The contract of the fork is kept: the volume of a copy on a device is the square of the
//! volume of the device times the volume of the sound (`audioInstance.ts`), the main device
//! falls back on the default one and the secondary one is done without when it will not open,
//! and a copy is over once it ran out on every device it plays on.

pub mod backend;
mod cache;
pub mod decoder;
pub mod devices;
pub mod mixer;
pub mod resample;

pub use backend::AudioEngine;
