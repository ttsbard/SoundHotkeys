//! Ports: the traits through which the crates talk to each other and to the UI.
//!
//! The playback engine (`ms-playback`) only knows the audio engine and the input engine
//! through [`AudioBackend`] and [`InputBackend`], and whatever has to reach the UI goes
//! through [`EventSink`]. That keeps the crates independent of each other at compile time and
//! lets tests stand in plain fakes.

use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::models::{
    ContainerSortedArgs, GroupProgressView, KeyRecordingArgs, KeyRecordingSession, PlayableNode,
    PlayablesAddedArgs, SettingsData, SoundboardAddedArgs, SoundboardData, WindowState,
};
use crate::playback::{
    AudioDeviceInfo, AudioLaunchItem, DeviceSlot, OutputTargets, PlayArgs, PlayableUuid,
    PlaybackEvent,
};

/// An error of the core: what the ports return and the storage layer fails with.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// The audio engine could not do what was asked (a device that will not open, a file that
    /// does not decode).
    #[error("audio error: {0}")]
    Audio(String),
    /// The input engine could not do what was asked (the keyboard hook, push to talk).
    #[error("input error: {0}")]
    Input(String),
    /// A playable, an instance, a recording session or a PTT handle that is not known.
    #[error("{0} is not found")]
    NotFound(String),
    #[error("{0}")]
    Other(String),
}

impl From<String> for CoreError {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

impl From<&str> for CoreError {
    fn from(message: &str) -> Self {
        Self::Other(message.to_owned())
    }
}

/// The audio engine (`ms-audio`): everything that touches sound cards and decoders.
pub trait AudioBackend: Send + Sync {
    /// Starts every item as its own instance, on all the targets at once. A failed call
    /// means nothing was started; a start that fails later is reported as
    /// [`PlaybackEvent::Failed`].
    fn play_batch(
        &self,
        items: Vec<AudioLaunchItem>,
        devices: OutputTargets,
        looped: bool,
    ) -> Result<(), CoreError>;

    /// Stops one launched copy. The other instances of the same sound keep playing.
    fn stop_instance(&self, instance_id: &str);

    /// Stops every instance.
    fn stop_all(&self);

    /// Whether the instances that are playing and the ones that start loop.
    fn set_loop(&self, looped: bool);

    /// Changes the volume of a device while its instances are playing.
    fn update_device_volume(&self, target: DeviceSlot, volume: f32);

    /// Moves one instance to a position.
    fn seek(&self, instance_id: &str, position_ms: u64);

    /// The output devices the user can pick from.
    fn list_output_devices(&self) -> Result<Vec<AudioDeviceInfo>, CoreError>;
}

/// The input engine (`ms-input`): global keyboard hook and virtual keys.
pub trait InputBackend: Send + Sync {
    /// Presses the keys down and keeps them down until the returned handle is released.
    /// Returns the handle of the hold.
    fn hold_ptt(&self, keys: &[u32]) -> Result<String, CoreError>;

    /// Lets the keys of a hold go. A handle that is not held is ignored.
    fn release_ptt(&self, handle: &str);

    /// Starts a key recording session: its id, and whether the keyboard hook reports the keys
    /// of it. The keys reach the UI as `keyRecordingProgress` events, and exactly one report
    /// ends the session — as recorded once every key of the recording has come back up, or as
    /// given up when it is stopped or an Escape goes down under it.
    fn start_recording(&self) -> Result<KeyRecordingSession, CoreError>;

    /// Ends a recording session, which reports itself as given up. The id of a session that
    /// was replaced, or is over already, ends nothing.
    fn stop_recording(&self, session_id: &str);

    /// Ends the recording session, whichever it is, which reports itself as given up: when the
    /// window that records loses the focus or goes away before it asks for its own session to
    /// end.
    fn stop_all_recording(&self);

    /// Says whether a text field of the window has the focus. While it does, the keys the
    /// user types are the field's, and set no hotkey off.
    fn set_text_input_active(&self, active: bool);
}

/// Where events go: the Tauri `AppHandle::emit` in the application, a [`RecordingSink`] in
/// tests.
pub trait EventSink: Send + Sync {
    fn emit(&self, event: AppEvent);
}

/// Declares [`AppEvent`] together with its wire names: every variant is serialized under the
/// event name it has in `src/shared/ipcEvents.ts`, and [`AppEvent::name`] returns the same
/// string, so the two cannot drift apart.
macro_rules! app_events {
    ( $( $(#[$doc:meta])* $variant:ident => $name:literal ( $payload:ty ) , )* ) => {
        /// An event sent to the UI, and to the other crates, through an [`EventSink`].
        ///
        /// The variants are the events of `src/shared/ipcEvents.ts`, in the order it lists
        /// them, plus [`AppEvent::Playback`] for the audio engine's reports. Serialized, an
        /// event is `{"<name>": <payload>}` with the name [`AppEvent::name`] returns.
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        pub enum AppEvent {
            $(
                $(#[$doc])*
                #[serde(rename = $name)]
                $variant($payload),
            )*
        }

        impl AppEvent {
            /// The event name on the wire: the key it has in `src/shared/ipcEvents.ts`.
            pub const fn name(&self) -> &'static str {
                match self {
                    $( AppEvent::$variant(_) => $name, )*
                }
            }

            /// The payload on its own, as the listener of the event receives it.
            pub fn payload(&self) -> Value {
                match self {
                    $( AppEvent::$variant(payload) => {
                        serde_json::to_value(payload).unwrap_or(Value::Null)
                    } )*
                }
            }
        }

        #[cfg(test)]
        const WIRE_NAMES: &[&str] = &[$($name),*];
    };
}

app_events! {
    /// The hotkeys are on or off.
    KeybindsStateChanged => "keybindsStateChanged" (bool),
    /// Sounds now play over each other, or stop each other.
    OverlapSoundsStateChanged => "overlapSoundsStateChanged" (bool),
    /// Sounds now loop, or play once.
    LoopSoundsChanged => "loopSoundsChanged" (bool),
    /// The settings changed; carries all of them.
    SettingsChanged => "settingsChanged" (SettingsData),
    PlayablesAdded => "playablesAdded" (PlayablesAddedArgs),
    PlayableChanged => "playableChanged" (PlayableNode),
    PlayableRemoved => "playableRemoved" (PlayableNode),
    /// Reasons, one per file, why the sounds of an import could not be added.
    SoundsAddFailed => "soundsAddFailed" (Vec<String>),
    GroupProgressChanged => "groupProgressChanged" (GroupProgressView),
    SoundboardAdded => "soundboardAdded" (SoundboardAddedArgs),
    SoundboardChanged => "soundboardChanged" (SoundboardData),
    SoundboardRemoved => "soundboardRemoved" (SoundboardData),
    ContainerSorted => "containerSorted" (ContainerSortedArgs),
    WindowStateChanged => "windowStateChanged" (WindowState),
    WindowFocusChanged => "windowFocusChanged" (bool),
    /// The keys pressed so far in a key recording session.
    KeyRecordingProgress => "keyRecordingProgress" (KeyRecordingArgs),
    CurrentSoundboardChanged => "currentSoundboardChanged" (SoundboardData),
    ZoomFactorChanged => "zoomFactorChanged" (f64),
    /// The window is about to go away, to the tray or with the application: what it still
    /// holds that is not saved is to be saved now, and `flush_completed` said when it is, with
    /// the number this carries (`window::flush` of the application). Sent to the window from
    /// there, not through the channel of the core.
    FlushRequested => "flushRequested" (u64),
    /// The copies of a launch, with their instance ids.
    Play => "play" (PlayArgs),
    /// The last instance of a playable stopped playing.
    Stop => "stop" (PlayableUuid),
    /// Uuids that started playing, from the root down to the sound.
    Playing => "playing" (Vec<String>),
    /// Uuids that stopped playing, from the root down to the sound.
    NotPlaying => "notPlaying" (Vec<String>),
    /// Why a launch could not play.
    PlayError => "playError" (String),
    /// A report of the audio engine about one launched copy; carries the seekbar position.
    Playback => "playbackEvent" (PlaybackEvent),
}

/// An [`EventSink`] that keeps every event in memory, in the order it was emitted: the stand-in
/// for the UI in tests.
#[derive(Debug, Default)]
pub struct RecordingSink {
    events: Mutex<Vec<AppEvent>>,
}

impl RecordingSink {
    pub fn new() -> Self {
        Self::default()
    }

    /// The events emitted so far.
    pub fn events(&self) -> Vec<AppEvent> {
        self.lock().clone()
    }

    /// Removes and returns the events emitted so far.
    pub fn take_events(&self) -> Vec<AppEvent> {
        std::mem::take(&mut self.lock())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<AppEvent>> {
        self.events.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl EventSink for RecordingSink {
    fn emit(&self, event: AppEvent) {
        self.lock().push(event);
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;
    use crate::models::{
        ActionName, BaseData, GroupProgressView, Locale, PlayableAddedArgs, SoundData,
    };
    use crate::playback::{AudioDeviceConfig, InstanceId};

    /// One event of every variant.
    fn samples() -> Vec<AppEvent> {
        let sound = || {
            PlayableNode::Sound(SoundData {
                base: BaseData::new("Airhorn"),
                path: PathBuf::from("D:\\Sounds\\airhorn.mp3"),
            })
        };
        let settings = || SettingsData {
            locale: Locale::Ru,
            ..SettingsData::default()
        };
        let instance = || InstanceId::new();

        vec![
            AppEvent::KeybindsStateChanged(true),
            AppEvent::OverlapSoundsStateChanged(false),
            AppEvent::LoopSoundsChanged(true),
            AppEvent::SettingsChanged(settings()),
            AppEvent::PlayablesAdded(PlayablesAddedArgs {
                playables: vec![PlayableAddedArgs {
                    playable: sound(),
                    is_playing: false,
                }],
                parent_uuid: "board".to_owned(),
                index: None,
                initial_expanded: Some(true),
            }),
            AppEvent::PlayableChanged(sound()),
            AppEvent::PlayableRemoved(sound()),
            AppEvent::SoundsAddFailed(vec!["a.mp3 is locked".to_owned()]),
            AppEvent::GroupProgressChanged(progress_view()),
            AppEvent::SoundboardAdded(SoundboardAddedArgs {
                soundboard: SoundboardData {
                    base: BaseData::new("Default"),
                    linked_folder: None,
                    children: Vec::new(),
                },
                index: Some(1),
                is_current: true,
            }),
            AppEvent::SoundboardChanged(SoundboardData {
                base: BaseData::new("Default"),
                linked_folder: None,
                children: vec![sound()],
            }),
            AppEvent::SoundboardRemoved(SoundboardData {
                base: BaseData::new("Default"),
                linked_folder: None,
                children: Vec::new(),
            }),
            AppEvent::ContainerSorted(ContainerSortedArgs {
                container_uuid: "board".to_owned(),
                items_uuids: vec!["a".to_owned(), "b".to_owned()],
            }),
            AppEvent::WindowStateChanged(WindowState::Maximized),
            AppEvent::WindowFocusChanged(false),
            AppEvent::KeyRecordingProgress(KeyRecordingArgs {
                uuid: "session".to_owned(),
                combination: vec![42, 57],
                completed: false,
                cancelled: false,
            }),
            AppEvent::CurrentSoundboardChanged(SoundboardData {
                base: BaseData::new("Default"),
                linked_folder: None,
                children: Vec::new(),
            }),
            AppEvent::ZoomFactorChanged(1.25),
            AppEvent::FlushRequested(7),
            AppEvent::Play(PlayArgs {
                data: crate::playback::PlayData {
                    sounds: vec![AudioLaunchItem {
                        uuid: PlayableUuid::new(),
                        instance_id: instance(),
                        path: PathBuf::from("D:\\Sounds\\airhorn.mp3"),
                        volume: 0.5,
                    }],
                    devices: vec![AudioDeviceConfig {
                        id: "default".to_owned(),
                        volume: 1.0,
                    }],
                    loops: false,
                },
                soft_error: true,
            }),
            AppEvent::Stop(PlayableUuid("sound".to_owned())),
            AppEvent::Playing(vec![
                "board".to_owned(),
                "group".to_owned(),
                "sound".to_owned(),
            ]),
            AppEvent::NotPlaying(vec!["sound".to_owned()]),
            AppEvent::PlayError("The group is empty.".to_owned()),
            AppEvent::Playback(PlaybackEvent::Progress {
                instance_id: instance(),
                position_ms: 1500,
                duration_ms: 4000,
            }),
        ]
    }

    fn progress_view() -> GroupProgressView {
        GroupProgressView {
            group_uuid: "group".to_owned(),
            played_count: 2,
            total_count: 5,
            played_child_uuids: vec!["a".to_owned(), "b".to_owned()],
        }
    }

    #[test]
    fn every_variant_has_the_wire_name_of_the_fork() {
        let expected = [
            "keybindsStateChanged",
            "overlapSoundsStateChanged",
            "loopSoundsChanged",
            "settingsChanged",
            "playablesAdded",
            "playableChanged",
            "playableRemoved",
            "soundsAddFailed",
            "groupProgressChanged",
            "soundboardAdded",
            "soundboardChanged",
            "soundboardRemoved",
            "containerSorted",
            "windowStateChanged",
            "windowFocusChanged",
            "keyRecordingProgress",
            "currentSoundboardChanged",
            "zoomFactorChanged",
            "flushRequested",
            "play",
            "stop",
            "playing",
            "notPlaying",
            "playError",
            "playbackEvent",
        ];
        assert_eq!(WIRE_NAMES, expected);

        // `name()` and `payload()` split the event exactly as it is serialized.
        for event in samples() {
            let mut whole = serde_json::Map::new();
            whole.insert(event.name().to_owned(), event.payload());
            assert_eq!(
                serde_json::to_value(&event).unwrap(),
                Value::Object(whole),
                "{}",
                event.name()
            );
        }
    }

    #[test]
    fn events_round_trip_through_json() {
        for event in samples() {
            let back: AppEvent =
                serde_json::from_value(serde_json::to_value(&event).unwrap()).unwrap();
            assert_eq!(back, event);
        }
    }

    #[test]
    fn event_payloads_use_the_field_names_of_the_fork() {
        let playing = AppEvent::Playing(vec!["a".to_owned()]);
        assert_eq!(
            serde_json::to_value(&playing).unwrap(),
            json!({ "playing": ["a"] })
        );

        // Where playables were put travels as `index`, and is left out when there is none.
        let added = |index| {
            serde_json::to_value(AppEvent::PlayablesAdded(PlayablesAddedArgs {
                playables: vec![],
                parent_uuid: "board".to_owned(),
                index,
                initial_expanded: None,
            }))
            .unwrap()
        };
        assert_eq!(
            added(Some(3)),
            json!({ "playablesAdded": { "playables": [], "parentUuid": "board", "index": 3 } })
        );
        assert_eq!(
            added(None),
            json!({ "playablesAdded": { "playables": [], "parentUuid": "board" } })
        );

        let progress = AppEvent::Playback(PlaybackEvent::Progress {
            instance_id: InstanceId("copy".to_owned()),
            position_ms: 1500,
            duration_ms: 4000,
        });
        assert_eq!(
            serde_json::to_value(&progress).unwrap(),
            json!({ "playbackEvent": { "progress": { "instanceId": "copy", "positionMs": 1500, "durationMs": 4000 } } })
        );

        // A recording session that was given up ends under the same name as its keys, with
        // nothing to keep.
        let given_up = AppEvent::KeyRecordingProgress(KeyRecordingArgs {
            uuid: "session".to_owned(),
            combination: Vec::new(),
            completed: false,
            cancelled: true,
        });
        assert_eq!(
            serde_json::to_value(&given_up).unwrap(),
            json!({ "keyRecordingProgress": { "uuid": "session", "combination": [], "completed": false, "cancelled": true } })
        );

        let settings = SettingsData {
            quick_action_states: [(ActionName::ToggleKeybinds, true)].into_iter().collect(),
            ..SettingsData::default()
        };
        assert_eq!(
            serde_json::to_value(AppEvent::SettingsChanged(settings)).unwrap(),
            json!({
                "settingsChanged": {
                    "closeAction": "tray",
                    "minimizeToTaskbar": true,
                    "mainDevice": "default",
                    "secondaryDevice": "",
                    "mainDeviceVolume": 1,
                    "secondaryDeviceVolume": 1,
                    "selectedSoundboard": 0,
                    "latestLogViewed": 0,
                    "showSoundDragTutorial": true,
                    "soundsLocation": "",
                    "pttKeys": [],
                    "processKeysOnRelease": false,
                    "windowSize": [],
                    "windowPosition": [],
                    "windowIsMaximized": false,
                    "quickActionKeys": {},
                    "quickActionStates": { "toggleKeybinds": true },
                    "locale": "en",
                    "theme": "dark",
                    "updates": {
                        "startupCheckEnabled": true,
                        "periodicCheckEnabled": false,
                        "checkIntervalDays": 1
                    }
                }
            })
        );
    }

    #[test]
    fn recording_sink_keeps_the_events_in_order() {
        let sink = RecordingSink::new();
        sink.emit(AppEvent::KeybindsStateChanged(true));
        sink.emit(AppEvent::ZoomFactorChanged(1.5));

        assert_eq!(
            sink.events(),
            vec![
                AppEvent::KeybindsStateChanged(true),
                AppEvent::ZoomFactorChanged(1.5),
            ]
        );

        assert_eq!(sink.take_events().len(), 2);
        assert!(sink.take_events().is_empty());
    }

    #[test]
    fn ports_are_usable_as_trait_objects() {
        struct Fakes;

        impl AudioBackend for Fakes {
            fn play_batch(
                &self,
                _items: Vec<AudioLaunchItem>,
                _devices: OutputTargets,
                _looped: bool,
            ) -> Result<(), CoreError> {
                Ok(())
            }
            fn stop_instance(&self, _instance_id: &str) {}
            fn stop_all(&self) {}
            fn set_loop(&self, _looped: bool) {}
            fn update_device_volume(&self, _target: DeviceSlot, _volume: f32) {}
            fn seek(&self, _instance_id: &str, _position_ms: u64) {}
            fn list_output_devices(&self) -> Result<Vec<AudioDeviceInfo>, CoreError> {
                Ok(Vec::new())
            }
        }

        impl InputBackend for Fakes {
            fn hold_ptt(&self, _keys: &[u32]) -> Result<String, CoreError> {
                Ok("handle".to_owned())
            }
            fn release_ptt(&self, _handle: &str) {}
            fn start_recording(&self) -> Result<KeyRecordingSession, CoreError> {
                Ok(KeyRecordingSession::tracked("session"))
            }
            fn stop_recording(&self, _session_id: &str) {}
            fn stop_all_recording(&self) {}
            fn set_text_input_active(&self, _active: bool) {}
        }

        // The engine holds the ports as `dyn` and shares them across threads.
        fn wire(_: &dyn AudioBackend, _: &dyn InputBackend, _: &dyn EventSink) {}

        let fakes = std::sync::Arc::new(Fakes);
        let sink = std::sync::Arc::new(RecordingSink::new());
        wire(fakes.as_ref(), fakes.as_ref(), sink.as_ref());

        sink.emit(AppEvent::KeybindsStateChanged(false));
        let shared = sink.clone();
        std::thread::spawn(move || shared.emit(AppEvent::KeybindsStateChanged(true)))
            .join()
            .unwrap();
        assert_eq!(
            sink.events(),
            vec![
                AppEvent::KeybindsStateChanged(false),
                AppEvent::KeybindsStateChanged(true),
            ]
        );
    }

    #[test]
    fn core_errors_convert_and_read_well() {
        assert_eq!(
            CoreError::from(std::io::Error::other("disk full")).to_string(),
            "io error: disk full"
        );
        assert_eq!(
            CoreError::Json(serde_json::from_str::<u8>("x").unwrap_err()).to_string(),
            "invalid JSON: expected value at line 1 column 1"
        );
        assert_eq!(
            CoreError::Input("hook is already running".to_owned()).to_string(),
            "input error: hook is already running"
        );
        assert_eq!(
            CoreError::Audio("no device".to_owned()).to_string(),
            "audio error: no device"
        );
        assert_eq!(
            CoreError::NotFound("session 1234".to_owned()).to_string(),
            "session 1234 is not found"
        );
        assert_eq!(
            CoreError::from("The group is empty.").to_string(),
            "The group is empty."
        );

        fn is_send_sync<T: Send + Sync>() {}
        is_send_sync::<CoreError>();
    }
}
