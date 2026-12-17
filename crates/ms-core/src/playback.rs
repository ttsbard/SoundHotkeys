//! The launch contract: what the playback engine (`ms-playback`) asks from the audio engine
//! (`ms-audio`) and what it hears back.
//!
//! The types continue the ones of `src/shared/models/dataInterfaces.ts`: [`AudioLaunchItem`]
//! is its `Audio`, [`AudioDeviceConfig`] its `IDevice` (`src/shared/interfaces.ts`), and
//! [`PlayArgs`] the payload of the `play` event.

use std::{fmt, path::PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::models::SettingsData;

macro_rules! string_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        pub struct $name(pub String);

        impl $name {
            /// A fresh random id, like `randomUUID()` in the fork.
            #[must_use]
            pub fn new() -> Self {
                Self(Uuid::new_v4().to_string())
            }

            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }
    };
}

string_id! {
    /// The uuid of a sound, a group or a soundboard, as saved in the settings.
    ///
    /// With Overlap on, the same sound can play in several copies at once: a launched copy is
    /// addressed by its [`InstanceId`], never by this id alone.
    PlayableUuid
}

string_id! {
    /// Identifies one launched copy of a sound. The audio engine reports it back when the copy
    /// starts, ends or fails to start.
    InstanceId
}

/// One launched copy of a sound (`Audio`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioLaunchItem {
    /// The sound that plays.
    pub uuid: PlayableUuid,
    /// Tells this copy apart from the other instances of the same sound.
    pub instance_id: InstanceId,
    /// The audio file.
    pub path: PathBuf,
    /// The effective volume: the volume of the sound multiplied by those of its parents.
    pub volume: f32,
}

/// An output device with the volume it plays at (`IDevice`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioDeviceConfig {
    /// The id the audio engine knows the device by; `"default"` is the system default one.
    pub id: String,
    pub volume: f32,
}

/// An output device as the audio engine lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDeviceInfo {
    pub id: String,
    /// The name the user sees.
    pub name: String,
    /// Whether this is the system default device.
    pub is_default: bool,
}

/// One of the two devices a sound can play on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DeviceSlot {
    Main,
    Secondary,
}

/// The devices a launch plays on: always the main one, and the secondary one when it is set
/// (`SettingsCache.getDevices()` in the fork).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputTargets {
    pub main: AudioDeviceConfig,
    pub secondary: Option<AudioDeviceConfig>,
}

impl OutputTargets {
    pub fn new(main: AudioDeviceConfig, secondary: Option<AudioDeviceConfig>) -> Self {
        Self { main, secondary }
    }

    /// The targets as the settings describe them: an empty secondary device means none.
    pub fn from_settings(settings: &SettingsData) -> Self {
        Self::new(
            AudioDeviceConfig {
                id: settings.main_device.clone(),
                volume: settings.main_device_volume as f32,
            },
            (!settings.secondary_device.is_empty()).then(|| AudioDeviceConfig {
                id: settings.secondary_device.clone(),
                volume: settings.secondary_device_volume as f32,
            }),
        )
    }

    /// The devices as a list, the shape of the `play` event: main first.
    pub fn to_devices(&self) -> Vec<AudioDeviceConfig> {
        let mut devices = vec![self.main.clone()];
        devices.extend(self.secondary.iter().cloned());
        devices
    }
}

/// What a launch plays (`PlayData`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayData {
    pub sounds: Vec<AudioLaunchItem>,
    pub devices: Vec<AudioDeviceConfig>,
    /// Whether the sounds start over when they end.
    pub loops: bool,
}

/// The payload of the `play` event (`IPlayArgs`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayArgs {
    pub data: PlayData,
    /// Whether a failure is reported without interrupting the user (a hotkey press) or has to
    /// be shown (a click).
    pub soft_error: bool,
}

/// A report of the audio engine about one launched copy. Serialized, a report is
/// `{"<kind>": {"instanceId": ..., ..}}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum PlaybackEvent {
    /// The copy is playing. From here on the launch counts: its group keeps the variant it
    /// consumed, even if the app closes before the sound ends.
    Started { instance_id: InstanceId },
    /// The copy ended, by itself or because it was stopped.
    Ended { instance_id: InstanceId },
    /// The copy could not start (a missing file, a device that will not open). The launch is
    /// undone: the group gets its variant back.
    Failed {
        instance_id: InstanceId,
        reason: String,
    },
    /// Where the copy is, for the seekbar.
    Progress {
        instance_id: InstanceId,
        position_ms: u64,
        duration_ms: u64,
    },
}

impl PlaybackEvent {
    /// The copy the report is about.
    pub fn instance_id(&self) -> &InstanceId {
        match self {
            Self::Started { instance_id }
            | Self::Ended { instance_id }
            | Self::Failed { instance_id, .. }
            | Self::Progress { instance_id, .. } => instance_id,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use uuid::Uuid;

    use super::*;

    #[test]
    fn ids_are_random_uuids_that_serialize_as_plain_strings() {
        let first = InstanceId::new();
        let second = InstanceId::new();
        assert_ne!(first, second);
        assert_eq!(
            Uuid::parse_str(first.as_str()).unwrap().get_version_num(),
            4
        );
        let playable = PlayableUuid::default();
        assert_eq!(Uuid::parse_str(&playable.0).unwrap().get_version_num(), 4);

        assert_eq!(serde_json::to_value(&first).unwrap(), json!(first.0));
        assert_eq!(first.to_string(), first.0);
        let back: InstanceId = serde_json::from_value(json!(first.0)).unwrap();
        assert_eq!(back, first);
    }

    #[test]
    fn a_launch_item_keeps_the_shape_of_the_fork_audio() {
        let item = AudioLaunchItem {
            uuid: PlayableUuid("sound".to_owned()),
            instance_id: InstanceId("copy".to_owned()),
            path: PathBuf::from("D:\\Sounds\\airhorn.mp3"),
            volume: 0.5,
        };
        let expected = json!({
            "uuid": "sound",
            "instanceId": "copy",
            "path": "D:\\Sounds\\airhorn.mp3",
            "volume": 0.5
        });
        assert_eq!(serde_json::to_value(&item).unwrap(), expected);
        let back: AudioLaunchItem = serde_json::from_value(expected).unwrap();
        assert_eq!(back, item);
    }

    #[test]
    fn playback_events_are_tagged_with_camel_case_fields() {
        let id = InstanceId("copy".to_owned());
        let events = [
            PlaybackEvent::Started {
                instance_id: id.clone(),
            },
            PlaybackEvent::Ended {
                instance_id: id.clone(),
            },
            PlaybackEvent::Failed {
                instance_id: id.clone(),
                reason: "file is missing".to_owned(),
            },
            PlaybackEvent::Progress {
                instance_id: id.clone(),
                position_ms: 1500,
                duration_ms: 4000,
            },
        ];
        let expected = [
            json!({ "started": { "instanceId": "copy" } }),
            json!({ "ended": { "instanceId": "copy" } }),
            json!({ "failed": { "instanceId": "copy", "reason": "file is missing" } }),
            json!({ "progress": { "instanceId": "copy", "positionMs": 1500, "durationMs": 4000 } }),
        ];
        for (event, expected) in events.iter().zip(&expected) {
            assert_eq!(&serde_json::to_value(event).unwrap(), expected);
            let back: PlaybackEvent = serde_json::from_value(expected.clone()).unwrap();
            assert_eq!(&back, event);
            assert_eq!(event.instance_id(), &id);
        }
    }

    #[test]
    fn output_targets_follow_the_settings() {
        let mut settings = SettingsData {
            main_device_volume: 0.8,
            ..SettingsData::default()
        };
        let main_only = OutputTargets::from_settings(&settings);
        assert_eq!(main_only.secondary, None);
        assert_eq!(
            main_only.to_devices(),
            vec![AudioDeviceConfig {
                id: "default".to_owned(),
                volume: 0.8
            }]
        );

        settings.secondary_device = "device-2".to_owned();
        settings.secondary_device_volume = 0.25;
        let both = OutputTargets::from_settings(&settings);
        assert_eq!(
            both.secondary.as_ref().map(|device| device.id.as_str()),
            Some("device-2")
        );
        assert_eq!(
            both.to_devices(),
            vec![
                AudioDeviceConfig {
                    id: "default".to_owned(),
                    volume: 0.8
                },
                AudioDeviceConfig {
                    id: "device-2".to_owned(),
                    volume: 0.25
                },
            ]
        );

        // The `play` event carries the device list and the backend takes the targets.
        let data = PlayData {
            sounds: Vec::new(),
            devices: both.to_devices(),
            loops: true,
        };
        let back: PlayData = serde_json::from_value(serde_json::to_value(&data).unwrap()).unwrap();
        assert_eq!(back, data);
        let back: OutputTargets =
            serde_json::from_value(serde_json::to_value(&both).unwrap()).unwrap();
        assert_eq!(back, both);
    }

    #[test]
    fn device_slots_are_named_on_the_wire() {
        assert_eq!(serde_json::to_value(DeviceSlot::Main).unwrap(), "main");
        assert_eq!(
            serde_json::to_value(DeviceSlot::Secondary).unwrap(),
            "secondary"
        );

        let info = AudioDeviceInfo {
            id: "device".to_owned(),
            name: "Speakers".to_owned(),
            is_default: true,
        };
        let back: AudioDeviceInfo =
            serde_json::from_value(serde_json::to_value(&info).unwrap()).unwrap();
        assert_eq!(back, info);
    }
}
