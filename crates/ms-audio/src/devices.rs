//! The output devices: the list the user picks from, and how the id of a device from the
//! settings becomes a stream.
//!
//! `get_output_devices`, `resolve_output_device` and `open_output_sink` of `audio/device.rs`
//! and `audio/player.rs` in `app-tts-v2`, on `cpal`. The reference told a device by its place
//! in the list, which changes as devices come and go; here the id of a device is its name, with
//! `#2`, `#3`... after it for a device that shares its name with the ones before it.
//! [`DEFAULT_DEVICE_ID`] is whatever device the system plays on.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, SizedSample,
};
use log::{info, warn};
use ms_core::{playback::AudioDeviceInfo, ports::CoreError};

use crate::{
    backend::{OpenedOutput, OutputOpener, Shared},
    mixer::BusFormat,
};

/// The id of whatever device the system plays on.
pub const DEFAULT_DEVICE_ID: &str = "default";

/// The ids of devices with these names, in this order: the name, and `#2`, `#3`... for a
/// device that shares its name with the ones before it.
pub(crate) fn ids_of(names: &[String]) -> Vec<String> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    names
        .iter()
        .map(|name| {
            let count = seen.entry(name.as_str()).or_default();
            *count += 1;
            match *count {
                1 => name.clone(),
                count => format!("{name} #{count}"),
            }
        })
        .collect()
}

/// Every output device with the name the user sees.
fn output_devices() -> Result<Vec<(String, cpal::Device)>, String> {
    let devices = cpal::default_host()
        .output_devices()
        .map_err(|error| format!("cannot list the output devices: {error}"))?;
    Ok(devices
        .filter_map(|device| match device.name() {
            Ok(name) => Some((name, device)),
            Err(error) => {
                warn!("an output device cannot be named: {error}");
                None
            }
        })
        .collect())
}

/// The output devices the user can pick from (`getAudioDevices()` of the fork).
pub fn list_output_devices() -> Result<Vec<AudioDeviceInfo>, CoreError> {
    let devices = output_devices().map_err(CoreError::Audio)?;
    let names: Vec<String> = devices.iter().map(|(name, _)| name.clone()).collect();
    // cpal does not say which device is the default one; it is the one with its name.
    let default = cpal::default_host()
        .default_output_device()
        .and_then(|device| device.name().ok());
    let mut default_found = false;

    Ok(devices
        .into_iter()
        .zip(ids_of(&names))
        .map(|((name, _), id)| {
            let is_default = !default_found && Some(name.as_str()) == default.as_deref();
            default_found |= is_default;
            AudioDeviceInfo {
                id,
                name,
                is_default,
            }
        })
        .collect())
}

/// The device an id from the settings stands for; `Err` when there is none.
pub fn find_output_device(id: &str) -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    if id.is_empty() || id == DEFAULT_DEVICE_ID {
        return host
            .default_output_device()
            .ok_or_else(|| "the system has no output device".to_owned());
    }

    let devices = output_devices()?;
    let names: Vec<String> = devices.iter().map(|(name, _)| name.clone()).collect();
    devices
        .into_iter()
        .zip(ids_of(&names))
        .find_map(|((_, device), device_id)| (device_id == id).then_some(device))
        .ok_or_else(|| format!("the output device '{id}' is not available"))
}

/// [`OutputOpener`] on the output devices of the machine.
pub(crate) fn output_opener() -> OutputOpener {
    Arc::new(|shared: &Arc<Shared>, bus, id| open_output(shared, bus, id))
}

/// Opens the device `id` stands for, rendered by the engine on `bus`.
fn open_output(shared: &Arc<Shared>, bus: usize, id: &str) -> Result<OpenedOutput, String> {
    let device = find_output_device(id)?;
    let name = device.name().unwrap_or_else(|_| id.to_owned());
    let supported = device
        .default_output_config()
        .map_err(|error| format!("the output device '{name}' cannot be used: {error}"))?;
    let config = supported.config();
    let format = BusFormat {
        sample_rate: config.sample_rate.0,
        channels: config.channels as usize,
    };
    if format.channels == 0 {
        return Err(format!("the output device '{name}' has no channels"));
    }

    let broken = Arc::new(AtomicBool::new(false));
    let retired = Arc::new(AtomicBool::new(false));
    let stream = match supported.sample_format() {
        cpal::SampleFormat::I8 => {
            build_stream::<i8>(&device, &config, shared, bus, &retired, &broken, &name)?
        }
        cpal::SampleFormat::I16 => {
            build_stream::<i16>(&device, &config, shared, bus, &retired, &broken, &name)?
        }
        cpal::SampleFormat::I32 => {
            build_stream::<i32>(&device, &config, shared, bus, &retired, &broken, &name)?
        }
        cpal::SampleFormat::I64 => {
            build_stream::<i64>(&device, &config, shared, bus, &retired, &broken, &name)?
        }
        cpal::SampleFormat::U8 => {
            build_stream::<u8>(&device, &config, shared, bus, &retired, &broken, &name)?
        }
        cpal::SampleFormat::U16 => {
            build_stream::<u16>(&device, &config, shared, bus, &retired, &broken, &name)?
        }
        cpal::SampleFormat::U32 => {
            build_stream::<u32>(&device, &config, shared, bus, &retired, &broken, &name)?
        }
        cpal::SampleFormat::U64 => {
            build_stream::<u64>(&device, &config, shared, bus, &retired, &broken, &name)?
        }
        cpal::SampleFormat::F32 => {
            build_stream::<f32>(&device, &config, shared, bus, &retired, &broken, &name)?
        }
        cpal::SampleFormat::F64 => {
            build_stream::<f64>(&device, &config, shared, bus, &retired, &broken, &name)?
        }
        other => {
            return Err(format!(
                "the output device '{name}' asks for a stream of {other}, which is not known"
            ));
        }
    };
    info!(
        "output device {bus} is '{name}' ({}), {} Hz, {} channels",
        if id == DEFAULT_DEVICE_ID {
            "the default one"
        } else {
            "as configured"
        },
        format.sample_rate,
        format.channels
    );

    Ok(OpenedOutput {
        format,
        broken,
        retired,
        stream: Box::new(stream),
    })
}

/// The stream of a device, playing what the mixer renders for `bus`.
fn build_stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    shared: &Arc<Shared>,
    bus: usize,
    retired: &Arc<AtomicBool>,
    broken: &Arc<AtomicBool>,
    name: &str,
) -> Result<cpal::Stream, String> {
    let format = BusFormat {
        sample_rate: config.sample_rate.0,
        channels: config.channels as usize,
    };
    // The mix of one callback, kept between them.
    let mut mix: Vec<f32> = Vec::new();
    let (shared, retired, broken) = (shared.clone(), retired.clone(), broken.clone());
    let failed = name.to_owned();

    let stream = device
        .build_output_stream(
            config,
            move |out: &mut [T], _| {
                // A stream on its way out is silent from this callback on.
                if retired.load(Ordering::Acquire) {
                    out.fill(T::from_sample(0.0));
                    return;
                }
                mix.resize(out.len(), 0.0);
                shared.render(bus, format, &mut mix);
                for (out, sample) in out.iter_mut().zip(&mix) {
                    *out = T::from_sample(*sample);
                }
            },
            move |error| {
                broken.store(true, Ordering::Release);
                log::error!("the output device '{failed}' failed: {error}");
            },
            None,
        )
        .map_err(|error| format!("cannot open the output device '{name}': {error}"))?;
    stream
        .play()
        .map_err(|error| format!("cannot start the output device '{name}': {error}"))?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_are_told_apart_by_their_names() {
        let ids = ids_of(&[
            "Speakers (USB)".to_owned(),
            "Headphones".to_owned(),
            "Speakers (USB)".to_owned(),
            "CABLE Input".to_owned(),
            "Speakers (USB)".to_owned(),
        ]);
        assert_eq!(
            ids,
            [
                "Speakers (USB)",
                "Headphones",
                "Speakers (USB) #2",
                "CABLE Input",
                "Speakers (USB) #3",
            ]
        );

        // The id of a device does not depend on where in the list it is.
        assert_eq!(
            ids_of(&["Headphones".to_owned(), "CABLE Input".to_owned()]),
            ["Headphones", "CABLE Input"]
        );
        assert!(ids_of(&[]).is_empty());
    }

    // CPAL 0.15 caches the WASAPI enumerator process-wide. Keep both hardware
    // checks on the thread that initializes its COM apartment.
    #[test]
    fn enumerate_and_resolve_output_devices() {
        the_devices_of_the_machine_are_listed();
        the_default_device_and_a_missing_one();
    }

    fn the_devices_of_the_machine_are_listed() {
        let devices = list_output_devices().unwrap();
        for device in &devices {
            eprintln!(
                "output device: {:?} (default: {})",
                device.id, device.is_default
            );
        }
        let ids: Vec<&str> = devices.iter().map(|device| device.id.as_str()).collect();
        let unique: std::collections::HashSet<&str> = ids.iter().copied().collect();
        assert_eq!(unique.len(), ids.len(), "{ids:?}");
        assert!(devices.iter().filter(|device| device.is_default).count() <= 1);

        // Every one of them stands for a device that can be opened.
        for device in devices {
            if let Err(error) = find_output_device(&device.id) {
                eprintln!("skipped: {error}");
            }
        }
    }

    fn the_default_device_and_a_missing_one() {
        let found = find_output_device(DEFAULT_DEVICE_ID);
        eprintln!(
            "default device: {:?}",
            found.as_ref().ok().and_then(|device| device.name().ok())
        );
        assert_eq!(found.is_err(), list_output_devices().unwrap().is_empty());

        let Err(missing) = find_output_device("a device that was never there") else {
            panic!("a device that was never there was found");
        };
        assert_eq!(
            missing,
            "the output device 'a device that was never there' is not available"
        );
    }
}
