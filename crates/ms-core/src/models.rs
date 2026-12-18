//! Data models and their JSON formats.
//!
//! The types mirror `src/shared/models/dataInterfaces.ts`, `src/shared/quickActions.ts` and
//! `src/shared/interfaces.ts` of `the Electron fork` 2.0.
//!
//! # JSON compatibility
//!
//! Deserialization accepts both shapes the fork produces for a playable:
//!
//! * what it saves (`getSavable()`): children under `playables` (a group) or `sounds` (a
//!   soundboard) and no `isGroup`;
//! * what it sends to the UI (`asData()`): `isGroup` and, for a group, `progress`.
//!
//! Missing, `null` or malformed fields get the same defaults as in the fork's `convert()`
//! loaders, which covers the formats of older versions: volumes in percent, `shortcut` instead
//! of `keys`, `url` instead of `path`, no `uuid`, quick action flags under their old names.
//! Serialization writes the saved shape with the UI fields (`isGroup`, `hasSounds`, `progress`)
//! added, and numbers the way JavaScript prints them (`1`, never `1.0`).

use std::{collections::BTreeMap, path::PathBuf};

use serde::ser::SerializeMap;
use serde::{
    de::{DeserializeOwned, Error as _},
    Deserialize, Deserializer, Serialize, Serializer,
};
use serde_json::{Map, Value};
use uuid::Uuid;

/// What a playable without a name is called, like in the fork.
const MISSING_NAME: &str = "¯\\_(ツ)_/¯";
/// What a sound without a path gets, like in the fork.
const MISSING_PATH: &str = "?";

// =====================================================================================
// Enumerations
// =====================================================================================

/// How a group picks what a launch plays (`GroupMode`).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "lowercase")]
pub enum GroupMode {
    /// Every launch plays the next child in order.
    #[default]
    Sequence,
    /// Every launch plays one child picked at random.
    Random,
    /// Every launch plays the first child.
    First,
    /// Every launch plays all the children together.
    Combine,
    /// The children play in a random order without repeats, one full cycle at a time.
    Shuffle,
}

/// What a launch does while the group itself is already playing (`GroupBusyPolicy`).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "camelCase")]
pub enum GroupBusyPolicy {
    /// Play by the usual rules: with Overlap off, what is playing is stopped first.
    #[default]
    App,
    /// The launch is skipped: nothing is stopped and the progress does not move.
    SkipWhenPlaying,
}

/// Language of the interface, saved in `Settings.json`. A profile without it, or with a
/// value that is not known, is English (`docs/roadmaps/004-localization.md`).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "lowercase")]
pub enum Locale {
    #[default]
    En,
    Ru,
}

/// The colors of the interface, saved in `Settings.json` (`05-ui.md` §6). A profile without
/// it, or with a value that is not known, is dark.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

impl Theme {
    /// The code stored in the settings and understood by `vars.css`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    /// The theme a saved value stands for; anything but a known code is dark.
    fn parse(value: Option<&str>) -> Self {
        match value {
            Some("light") => Self::Light,
            _ => Self::Dark,
        }
    }
}

impl Locale {
    /// The code stored in the settings and used in the names of the language packs.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ru => "ru",
        }
    }

    /// The locale a saved value stands for; anything but a known code is English.
    fn parse(value: Option<&str>) -> Self {
        match value {
            Some("ru") => Self::Ru,
            _ => Self::En,
        }
    }
}

/// A quick action (`actionNames` in `quickActions.ts`). On the wire an action is its name,
/// the key it has in `quickActionKeys` and `quickActionStates`.
///
/// The declaration order is the one of `actionNames`, which is also the order the fork saves
/// the actions in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActionName {
    StopSounds,
    PlayRandomSound,
    ToggleKeybinds,
    ToggleSoundOverlap,
    ToggleSoundLooping,
}

impl ActionName {
    /// Every action, in the order of `actionNames`.
    pub const ALL: [Self; 5] = [
        Self::StopSounds,
        Self::PlayRandomSound,
        Self::ToggleKeybinds,
        Self::ToggleSoundOverlap,
        Self::ToggleSoundLooping,
    ];

    /// The name of the action as it is saved and as the UI knows it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StopSounds => "stopSounds",
            Self::PlayRandomSound => "playRandomSound",
            Self::ToggleKeybinds => "toggleKeybinds",
            Self::ToggleSoundOverlap => "toggleSoundOverlap",
            Self::ToggleSoundLooping => "toggleSoundLooping",
        }
    }

    /// Whether the action is on in a new profile (`actionDefaults`, where `null` means off).
    pub const fn default_state(self) -> bool {
        match self {
            Self::ToggleKeybinds => true,
            Self::StopSounds
            | Self::PlayRandomSound
            | Self::ToggleSoundOverlap
            | Self::ToggleSoundLooping => false,
        }
    }
}

/// State of the main window (`WindowState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowState {
    Minimized,
    Restored,
    Maximized,
}

/// State of the auto-update (`UpdaterState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdaterState {
    Unknown,
    Downloaded,
    Downloading,
    UpToDate,
}

// =====================================================================================
// Playables
// =====================================================================================

/// The fields every playable has (`IBaseData`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BaseData {
    /// Stable identity of the node, kept across restarts. A node saved without one (a file of
    /// a version before uuids) gets a fresh one when it is loaded.
    pub uuid: String,
    pub name: String,
    /// Share of the volume inherited from the parent, from 0 to 1. A saved value above 1 is
    /// a percentage of an older version and is read as such.
    #[serde(serialize_with = "serialize_js_number")]
    pub volume: f64,
    /// Keycodes of the hotkey, as `uiohook` reports them (`src/shared/keys.ts`, see
    /// [`crate::keys`]). An entry that is not a keycode makes the whole list unreadable, and
    /// the hotkey is then off.
    pub keys: Vec<u32>,
}

impl BaseData {
    /// A playable with a fresh uuid, full volume and no hotkey, like `BaseProperties` gets
    /// when the fork creates a playable.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            uuid: new_uuid(),
            name: name.into(),
            volume: 1.0,
            keys: Vec::new(),
        }
    }

    /// The transcription of `BaseProperties.convert()`.
    fn from_json(data: &Map<String, Value>) -> Self {
        Self {
            // A saved uuid is kept as it is, and an empty one is as good as none.
            uuid: string(data, "uuid")
                .filter(|uuid| !uuid.is_empty())
                .map_or_else(new_uuid, str::to_owned),
            name: string(data, "name").unwrap_or(MISSING_NAME).to_owned(),
            volume: number(data, "volume").map_or(1.0, legacy_volume),
            keys: first(data, &["keys", "shortcut"], keycodes).unwrap_or_default(),
        }
    }
}

impl Default for BaseData {
    fn default() -> Self {
        Self::new(String::new())
    }
}

/// A single sound (`ISoundData`).
#[derive(Debug, Clone, PartialEq)]
pub struct SoundData {
    pub base: BaseData,
    /// The audio file. A sound saved without `path` (or without `url`, in older files) keeps
    /// the fork's placeholder `"?"` and fails to play until it is fixed.
    pub path: PathBuf,
}

impl SoundData {
    /// The transcription of `Sound.convert()`.
    fn from_json(data: &Map<String, Value>) -> Self {
        Self {
            base: BaseData::from_json(data),
            path: first(data, &["path", "url"], Value::as_str)
                .map_or_else(|| PathBuf::from(MISSING_PATH), PathBuf::from),
        }
    }
}

impl Serialize for SoundData {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(6))?;
        write_base(&mut map, &self.base)?;
        map.serialize_entry("path", &self.path)?;
        map.serialize_entry("isGroup", &false)?;
        map.end()
    }
}

impl<'de> Deserialize<'de> for SoundData {
    /// From the data of one sound, as the window sends a sound to be added (`addSounds`): what
    /// it lacks is what a saved sound without it has.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Map::deserialize(deserializer).map(|data| Self::from_json(&data))
    }
}

/// A group of playables (`IGroupData`).
#[derive(Debug, Clone, PartialEq)]
pub struct GroupData {
    pub base: BaseData,
    /// The direct children in display order.
    pub children: Vec<PlayableNode>,
    pub mode: GroupMode,
    pub busy_policy: GroupBusyPolicy,
    /// Snapshot of the playback progress for the UI (`getProgressView()`). The playback
    /// engine is the source of truth: what a file carries is what was last shown.
    pub progress: Option<GroupProgressView>,
}

impl GroupData {
    /// The transcription of `Group.convert()`.
    fn from_json(data: &Map<String, Value>) -> serde_json::Result<Self> {
        Ok(Self {
            base: BaseData::from_json(data),
            children: children(data, &["playables", "children"])?,
            mode: parse(data.get("mode")).unwrap_or_default(),
            busy_policy: parse(data.get("busyPolicy")).unwrap_or_default(),
            progress: parse(data.get("progress")),
        })
    }
}

impl Serialize for GroupData {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(8 + usize::from(self.progress.is_some())))?;
        write_base(&mut map, &self.base)?;
        map.serialize_entry("playables", &self.children)?;
        map.serialize_entry("mode", &self.mode)?;
        map.serialize_entry("busyPolicy", &self.busy_policy)?;
        map.serialize_entry("isGroup", &true)?;
        if let Some(progress) = &self.progress {
            map.serialize_entry("progress", progress)?;
        }
        map.end()
    }
}

/// A soundboard: the root of a tree of playables (`ISoundboardData`).
#[derive(Debug, Clone, PartialEq)]
pub struct SoundboardData {
    pub base: BaseData,
    /// Folder whose audio files are mirrored into the soundboard.
    pub linked_folder: Option<PathBuf>,
    /// The direct children in display order.
    pub children: Vec<PlayableNode>,
}

impl SoundboardData {
    /// Whether the soundboard has at least one direct child (`hasSounds`).
    pub fn has_sounds(&self) -> bool {
        !self.children.is_empty()
    }

    /// The transcription of `Soundboard.convert()`.
    fn from_json(data: &Map<String, Value>) -> serde_json::Result<Self> {
        Ok(Self {
            base: BaseData::from_json(data),
            linked_folder: string(data, "linkedFolder").map(PathBuf::from),
            children: children(data, &["playables", "sounds"])?,
        })
    }
}

impl Serialize for SoundboardData {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(8))?;
        write_base(&mut map, &self.base)?;
        map.serialize_entry("linkedFolder", &self.linked_folder)?;
        map.serialize_entry("sounds", &self.children)?;
        map.serialize_entry("hasSounds", &self.has_sounds())?;
        map.serialize_entry("isGroup", &false)?;
        map.end()
    }
}

impl<'de> Deserialize<'de> for SoundboardData {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        value
            .as_object()
            .ok_or_else(|| D::Error::custom("a soundboard must be a JSON object"))
            .and_then(|data| SoundboardData::from_json(data).map_err(D::Error::custom))
    }
}

/// A sound or a group: anything that can sit inside a soundboard.
#[derive(Debug, Clone, PartialEq)]
pub enum PlayableNode {
    Sound(SoundData),
    Group(GroupData),
}

impl PlayableNode {
    pub fn base(&self) -> &BaseData {
        match self {
            Self::Sound(sound) => &sound.base,
            Self::Group(group) => &group.base,
        }
    }

    pub fn base_mut(&mut self) -> &mut BaseData {
        match self {
            Self::Sound(sound) => &mut sound.base,
            Self::Group(group) => &mut group.base,
        }
    }

    pub fn uuid(&self) -> &str {
        &self.base().uuid
    }

    pub fn keys(&self) -> &[u32] {
        &self.base().keys
    }

    pub fn is_group(&self) -> bool {
        matches!(self, Self::Group(_))
    }

    /// The transcription of `convertChildren()`.
    fn from_json(value: Value) -> serde_json::Result<Self> {
        let data = value
            .as_object()
            .ok_or_else(|| serde_json::Error::custom("a playable must be a JSON object"))?;

        // An explicit `isGroup` (the UI format) wins; otherwise a node with children and a
        // mode is a group and everything else is a sound.
        let is_group = match data.get("isGroup").and_then(Value::as_bool) {
            Some(is_group) => is_group,
            None => {
                data.contains_key("mode")
                    && (data.contains_key("playables") || data.contains_key("children"))
            }
        };

        Ok(if is_group {
            Self::Group(GroupData::from_json(data)?)
        } else {
            Self::Sound(SoundData::from_json(data))
        })
    }
}

impl Serialize for PlayableNode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Sound(sound) => sound.serialize(serializer),
            Self::Group(group) => group.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for PlayableNode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        PlayableNode::from_json(Value::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

/// UI-facing snapshot of the playback progress of a single group (`IGroupProgressView`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupProgressView {
    pub group_uuid: String,
    /// Shuffle: how many entries of the current cycle already played. Sequence: the 1-based
    /// position of the last played child, or 0 when nothing was played yet or the progress
    /// was reset. Other modes: 0.
    pub played_count: usize,
    /// The current number of direct children of the group.
    pub total_count: usize,
    /// Shuffle: the uuids of the entries of the current cycle that already played. Other
    /// modes: empty.
    pub played_child_uuids: Vec<String>,
}

// =====================================================================================
// Playback state
// =====================================================================================

/// The persisted playback progress of every group, the content of `PlaybackState.json`. It is
/// stored apart from the soundboards so that renaming a sound or moving the volume slider
/// does not touch it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackStateData {
    /// The progress of each group, by the uuid of the group. Entries that do not parse are
    /// dropped when the file is read instead of failing the whole state.
    #[serde(default, deserialize_with = "de_groups")]
    pub groups: BTreeMap<String, GroupProgress>,
}

/// The persisted playback progress of a single group (`GroupProgress`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupProgress {
    /// The mode at the time the progress was captured. The progress is dropped when the group
    /// uses another mode.
    pub mode: GroupMode,
    /// The uuids of the direct children at capture time. On restore only the set has to match:
    /// the same entries in another order are accepted and the state is rebuilt by uuid.
    pub child_uuids: Vec<String>,
    /// The cursor of the sequence mode: the index of the last played child, or the position in
    /// front of the upcoming child after that one was removed. -1 when nothing was played yet.
    pub sequence_index: isize,
    /// The planned order of the current shuffle cycle.
    pub shuffle_order: Vec<String>,
    /// The position inside the shuffle cycle; equals `shuffle_order.len()` once the cycle is
    /// exhausted.
    pub shuffle_index: usize,
    /// The uuid of the child that was selected last, or `None` (saved as `null`).
    pub last_choice_uuid: Option<String>,
}

// =====================================================================================
// Settings
// =====================================================================================

/// The settings of the user (`ISettingsData`): the content of `Settings.json`, also sent to
/// the UI whole on every change.
///
/// A field that is missing, `null` or of the wrong type falls back to its default, like in the
/// fork's `Settings.convert()`, so a profile of an older version loads as it is. For the same
/// reason the type cannot carry a partial update coming from the UI.
/// What the `×` of the title bar does (`docs/roadmaps/07-startup-and-window.md`). `Alt+F4`
/// and every close of the system end the application whatever this says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CloseAction {
    /// The application stays, with its tray: the window is destroyed once it handed over what
    /// it holds, and the tray brings it back.
    Tray,
    /// The application ends, tray included.
    Exit,
}

/// The zoom a window is made with: the 100% a webview starts at. A profile saved without a
/// zoom is read as this, and one at this is saved without it.
pub const DEFAULT_ZOOM: f64 = 1.0;

/// How far the zoom of the main window goes: the range of its slider and of its shortcuts
/// (`renderer/settingsForm.ts`, `transport/tauri.ts`).
pub const MIN_ZOOM: f64 = 0.2;
pub const MAX_ZOOM: f64 = 2.0;

/// The least and the greatest interval of the periodic update check, in days
/// (`docs/roadmaps/09-updates.md`).
pub const UPDATES_MIN_INTERVAL_DAYS: u32 = 1;
pub const UPDATES_MAX_INTERVAL_DAYS: u32 = 7;

/// A release the last update check found: one shape for the answer of the
/// `updates_get_status` command and for the copy in
/// `<app data>/SoundHotkeys/updates/state.json`, so the window restores it
/// after a restart. The notes are plain text already: control characters are
/// dropped and the length is capped before one of these is made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRelease {
    /// The version of the release without a leading `v`, readable as SemVer.
    pub version: String,
    /// The title of the release, as GitHub announces it.
    pub name: Option<String>,
    /// What the release says, as plain text the window shows read-only.
    pub notes: String,
    /// The page of the release on github.com.
    pub url: String,
    /// When GitHub published the release, RFC3339.
    pub published_at: Option<String>,
}

fn default_updates_startup_check_enabled() -> bool {
    true
}

fn default_updates_periodic_check_enabled() -> bool {
    false
}

fn default_updates_check_interval_days() -> u32 {
    UPDATES_MIN_INTERVAL_DAYS
}

/// The schedule of the update checks (`docs/roadmaps/09-updates.md`, stage 2):
/// the two switches and the interval alone. What the checks found — the last
/// release, the times and the code of the last attempt, the hidden version —
/// lives in `<app data>/SoundHotkeys/updates/state.json` instead, so a check
/// never rewrites `Settings.json`. A profile of an older version has no
/// `updates` section: one check at startup, none periodic, a one-day interval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettings {
    /// One check when the process starts, whatever a window does then.
    pub startup_check_enabled: bool,
    /// A check when the interval has passed, while the application is up —
    /// window or tray.
    pub periodic_check_enabled: bool,
    /// The days between the periodic checks (1..=7).
    pub check_interval_days: u32,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            startup_check_enabled: default_updates_startup_check_enabled(),
            periodic_check_enabled: default_updates_periodic_check_enabled(),
            check_interval_days: default_updates_check_interval_days(),
        }
    }
}

impl UpdateSettings {
    /// The interval brought into 1..=7: what a schedule asks for is kept inside the
    /// range the slider of the window offers.
    pub fn clamp_interval_days(days: u32) -> u32 {
        days.clamp(UPDATES_MIN_INTERVAL_DAYS, UPDATES_MAX_INTERVAL_DAYS)
    }

    /// The `updates` section of a profile, as every setting is read: a field
    /// that is missing, `null` or of the wrong type is its default, and an
    /// interval outside the range is brought to the nearest end.
    pub fn from_json(data: &Map<String, Value>) -> Self {
        Self {
            startup_check_enabled: data
                .get("startupCheckEnabled")
                .and_then(Value::as_bool)
                .unwrap_or_else(default_updates_startup_check_enabled),
            periodic_check_enabled: data
                .get("periodicCheckEnabled")
                .and_then(Value::as_bool)
                .unwrap_or_else(default_updates_periodic_check_enabled),
            check_interval_days: data
                .get("checkIntervalDays")
                .and_then(Value::as_u64)
                .map_or_else(default_updates_check_interval_days, |days| {
                    Self::clamp_interval_days(u32::try_from(days).unwrap_or(u32::MAX))
                }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsData {
    /// What the `×` of the title bar does.
    pub close_action: CloseAction,
    /// Whether a minimized window stays on the taskbar: what the "−" button does. When it
    /// does not, the window goes to the tray instead, and only the tray is left of it.
    pub minimize_to_taskbar: bool,
    /// Whether the application starts when the user signs into Windows. The settings alone do
    /// not make it so: the entry it is kept in is the registry of the current user
    /// (`autostart.rs` of the shell), and the shell brings it in line as the window saves
    /// this. A profile of an older version has no answer for it: off. Saved only while on,
    /// like a zoom is saved only off 100%.
    #[serde(skip_serializing_if = "is_off")]
    pub start_on_windows_login: bool,
    /// Whether such a start begins without the window, in the tray alone. It acts only when
    /// the application starts with Windows; a start by hand always shows the window.
    #[serde(skip_serializing_if = "is_off")]
    pub start_minimized_to_tray: bool,
    /// Id of the main output device; `"default"` is the system default one.
    pub main_device: String,
    /// Id of the secondary output device; empty when every sound plays on the main one only.
    pub secondary_device: String,
    #[serde(serialize_with = "serialize_js_number")]
    pub main_device_volume: f64,
    #[serde(serialize_with = "serialize_js_number")]
    pub secondary_device_volume: f64,
    /// The index of the current soundboard in the list.
    pub selected_soundboard: usize,
    /// The uuid of the current soundboard, which `selected_soundboard` is the index of. It
    /// comes first when the two disagree: a profile of a version before it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_soundboard_uuid: Option<String>,
    /// The number of the last changelog the user has seen.
    pub latest_log_viewed: usize,
    pub show_sound_drag_tutorial: bool,
    /// Where imported sounds are copied to; empty stands for the default `<app data>/Sounds`.
    pub sounds_location: PathBuf,
    /// The keys to hold down while a sound plays (push to talk).
    pub ptt_keys: Vec<u32>,
    /// Hotkeys fire on the first key released instead of on the keys pressed.
    pub process_keys_on_release: bool,
    /// The last size of the main window: `[width, height]`.
    #[serde(serialize_with = "serialize_js_numbers")]
    pub window_size: Vec<f64>,
    /// The last position of the main window: `[x, y]`.
    #[serde(serialize_with = "serialize_js_numbers")]
    pub window_position: Vec<f64>,
    pub window_is_maximized: bool,
    /// The hotkey of every quick action that has one.
    pub quick_action_keys: BTreeMap<ActionName, Vec<u32>>,
    /// Whether each quick action is on.
    pub quick_action_states: BTreeMap<ActionName, bool>,
    /// The language of the interface. Profiles saved before it existed are English.
    pub locale: Locale,
    /// The colors of the interface. Profiles saved before it existed are dark.
    pub theme: Theme,
    /// The zoom of the main window, the factor of its webview. Profiles saved before it existed
    /// are at 100%; one that is not saved is left out of the file, as a profile of the fork is.
    #[serde(
        serialize_with = "serialize_js_number",
        skip_serializing_if = "is_default_zoom"
    )]
    pub zoom_factor: f64,
    /// The schedule of the update checks. A profile of an older version has
    /// none of it: one check at startup, none periodic, a one-day interval.
    pub updates: UpdateSettings,
}

impl Default for SettingsData {
    /// A new profile: the defaults of the table of `docs/roadmaps/07-startup-and-window.md`.
    /// The `×` leaves the application in its tray and the "−" minimizes on the taskbar, and
    /// neither way of starting with Windows is on. A profile of the fork is another thing
    /// altogether: it is read (`from_json`), not defaulted.
    fn default() -> Self {
        Self {
            close_action: CloseAction::Tray,
            minimize_to_taskbar: true,
            start_on_windows_login: false,
            start_minimized_to_tray: false,
            main_device: "default".to_owned(),
            secondary_device: String::new(),
            main_device_volume: 1.0,
            secondary_device_volume: 1.0,
            selected_soundboard: 0,
            selected_soundboard_uuid: None,
            latest_log_viewed: 0,
            show_sound_drag_tutorial: true,
            sounds_location: PathBuf::new(),
            ptt_keys: Vec::new(),
            process_keys_on_release: false,
            window_size: Vec::new(),
            window_position: Vec::new(),
            window_is_maximized: false,
            quick_action_keys: BTreeMap::new(),
            quick_action_states: default_quick_action_states(),
            locale: Locale::default(),
            theme: Theme::default(),
            zoom_factor: DEFAULT_ZOOM,
            updates: UpdateSettings::default(),
        }
    }
}

/// Whether the zoom is the one every window is made with, which is not worth a line of the file.
fn is_default_zoom(zoom: &f64) -> bool {
    *zoom == DEFAULT_ZOOM
}

/// Whether the flag is the off every profile starts with: not worth a line of the file, like
/// a zoom at 100%.
fn is_off(flag: &bool) -> bool {
    !*flag
}

/// A saved zoom as a window can show it: one outside its range is brought to the nearest end.
fn zoom_in_range(zoom: f64) -> f64 {
    if zoom.is_finite() {
        zoom.clamp(MIN_ZOOM, MAX_ZOOM)
    } else {
        DEFAULT_ZOOM
    }
}

impl<'de> Deserialize<'de> for SettingsData {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        // A file that is not an object at all gives a new profile, like a missing file does.
        let defaults = Self::default();
        Ok(value.as_object().map_or(defaults, Self::from_json))
    }
}

impl SettingsData {
    /// Whether a quick action is on. A profile whose flags are incomplete, or that predates
    /// the action, has it off, like in the fork where a missing flag is falsy.
    pub fn action_is_on(&self, action: ActionName) -> bool {
        self.quick_action_states
            .get(&action)
            .copied()
            .unwrap_or(false)
    }

    /// The index of the current soundboard among `soundboards`: the place of the one the uuid
    /// names when it is there, else the selected index while it is in the list, else 0.
    pub fn selected_soundboard_index(&self, soundboards: &[SoundboardData]) -> usize {
        if let Some(index) = self
            .selected_soundboard_uuid
            .as_deref()
            .and_then(|uuid| soundboards.iter().position(|board| board.base.uuid == uuid))
        {
            return index;
        }
        let selected = self.selected_soundboard;
        if selected < soundboards.len() {
            selected
        } else {
            0
        }
    }

    /// The transcription of `Settings.convert()`.
    fn from_json(data: &Map<String, Value>) -> Self {
        // A profile of an older version has neither of the two settings that replaced
        // `minToTray`, whose two answers said both ways of leaving: to the tray when it was
        // on, a quit and a plain minimize when it was off.
        let min_to_tray = boolean(data, "minToTray").unwrap_or(true);
        let (close_action, minimize_to_taskbar) = closing(data, min_to_tray);
        Self {
            close_action,
            minimize_to_taskbar,
            start_on_windows_login: boolean(data, "startOnWindowsLogin").unwrap_or(false),
            start_minimized_to_tray: boolean(data, "startMinimizedToTray").unwrap_or(false),
            main_device: string(data, "mainDevice").unwrap_or("default").to_owned(),
            secondary_device: string(data, "secondaryDevice")
                .unwrap_or_default()
                .to_owned(),
            main_device_volume: number(data, "mainDeviceVolume").map_or(1.0, legacy_volume),
            secondary_device_volume: number(data, "secondaryDeviceVolume")
                .map_or(1.0, legacy_volume),
            selected_soundboard: index(data, "selectedSoundboard"),
            selected_soundboard_uuid: string(data, "selectedSoundboardUuid")
                .filter(|uuid| !uuid.is_empty())
                .map(str::to_owned),
            latest_log_viewed: index(data, "latestLogViewed"),
            show_sound_drag_tutorial: boolean(data, "showSoundDragTutorial").unwrap_or(true),
            sounds_location: string(data, "soundsLocation").unwrap_or_default().into(),
            ptt_keys: data.get("pttKeys").and_then(keycodes).unwrap_or_default(),
            process_keys_on_release: boolean(data, "processKeysOnRelease").unwrap_or(false),
            window_size: numbers(data, "windowSize"),
            window_position: numbers(data, "windowPosition"),
            window_is_maximized: boolean(data, "windowIsMaximized").unwrap_or(false),
            quick_action_keys: quick_action_keys(data),
            quick_action_states: quick_action_states(data),
            locale: Locale::parse(string(data, "locale")),
            theme: Theme::parse(string(data, "theme")),
            zoom_factor: number(data, "zoomFactor").map_or(DEFAULT_ZOOM, zoom_in_range),
            updates: object(data, "updates")
                .map_or_else(UpdateSettings::default, UpdateSettings::from_json),
        }
    }
}

/// The quick action flags of a new profile (`getDefaultQuickActionStates`).
fn default_quick_action_states() -> BTreeMap<ActionName, bool> {
    ActionName::ALL
        .iter()
        .map(|&action| (action, action.default_state()))
        .collect()
}

/// Reads `quickActionKeys` and the names the hotkeys had before quick actions existed
/// (`migrateQuickActionKeys`).
fn quick_action_keys(data: &Map<String, Value>) -> BTreeMap<ActionName, Vec<u32>> {
    let mut keys: BTreeMap<ActionName, Vec<u32>> = object(data, "quickActionKeys")
        .map(|saved| {
            ActionName::ALL
                .iter()
                .filter_map(|&action| Some((action, keycodes(saved.get(action.as_str())?)?)))
                .collect()
        })
        .unwrap_or_default();

    for (old_name, action) in [
        ("enableKeybindsKeys", ActionName::ToggleKeybinds),
        ("stopSoundsKeys", ActionName::StopSounds),
        ("randomSoundKeys", ActionName::PlayRandomSound),
    ] {
        if let Some(saved) = data.get(old_name).and_then(keycodes) {
            keys.insert(action, saved);
        }
    }
    keys
}

/// Reads `quickActionStates` and the flags that had their own names before quick actions
/// existed (`migrateQuickActionStates`). A file without the object gives a new profile's flags.
fn quick_action_states(data: &Map<String, Value>) -> BTreeMap<ActionName, bool> {
    let mut states = object(data, "quickActionStates")
        .map(|saved| {
            ActionName::ALL
                .iter()
                .filter_map(|&action| Some((action, boolean(saved, action.as_str())?)))
                .collect()
        })
        .unwrap_or_else(default_quick_action_states);

    for (old_name, action) in [
        ("enableKeybinds", ActionName::ToggleKeybinds),
        ("overlapSounds", ActionName::ToggleSoundOverlap),
    ] {
        if let Some(saved) = boolean(data, old_name) {
            states.insert(action, saved);
        }
    }
    states
}

// =====================================================================================
// Event payloads
// =====================================================================================

/// A playable the UI shows, with what cannot be known from the data itself (`PlayableAddedArgs`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayableAddedArgs {
    pub playable: PlayableNode,
    /// Whether the playable has a copy playing right now.
    pub is_playing: bool,
}

/// Playables added to a container (`PlayablesAddedArgs`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayablesAddedArgs {
    pub playables: Vec<PlayableAddedArgs>,
    pub parent_uuid: String,
    /// Where the first of them was put. Left out for sounds appended to a soundboard: the
    /// window puts them at the end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<usize>,
    /// Set only when the playables were just created, never when moved: a new group is shown
    /// expanded right away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_expanded: Option<bool>,
}

/// A soundboard added to the list (`SoundboardAddedArgs`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundboardAddedArgs {
    pub soundboard: SoundboardData,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<usize>,
    pub is_current: bool,
}

/// A container whose children were sorted (`ContainerSortedArgs`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContainerSortedArgs {
    pub container_uuid: String,
    pub items_uuids: Vec<String>,
}

/// The keys pressed so far in a running key recording session (`KeyRecordingArgs`): what is
/// down while the session runs, and the one report that ends it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyRecordingArgs {
    /// The id of the recording session.
    pub uuid: String,
    /// The keys of the recording: what is down while the session runs and what the first
    /// release latched once the keys came back up (`completed`). Empty when the session was
    /// given up (`cancelled`).
    pub combination: Vec<u32>,
    /// Whether this is the final report of a session that recorded its keys: the port ends a
    /// session by itself once every key of the recording has come back up.
    #[serde(default)]
    pub completed: bool,
    /// Whether this is the final report of a session that was given up instead, keeping
    /// nothing: an Escape went down under it, or it was stopped — by its recorder, by a window
    /// that lost the focus or went away, or by a session that started over it.
    #[serde(default)]
    pub cancelled: bool,
}

impl KeyRecordingArgs {
    /// Whether this report ends the session. A session has exactly one such report, completed
    /// or cancelled, and reports nothing after it.
    pub fn is_end(&self) -> bool {
        self.completed || self.cancelled
    }

    /// The final report of the session `uuid`, which was given up: it keeps nothing.
    pub fn given_up(uuid: &str) -> Self {
        Self {
            uuid: uuid.to_owned(),
            combination: Vec::new(),
            completed: false,
            cancelled: true,
        }
    }
}

/// A key recording session as the input engine started it: what `start_key_recording_session`
/// answers the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyRecordingSession {
    /// The id of the session: what its `keyRecordingProgress` events carry, and what ends it.
    pub session_id: String,
    /// Whether the keyboard hook reports the keys of the session. Without a hook no key is
    /// reported: the window reads them off its own keyboard events, and ends the session by
    /// its id all the same.
    pub hook_available: bool,
}

impl KeyRecordingSession {
    /// A session the keyboard hook reports the keys of.
    pub fn tracked(session_id: impl Into<String>) -> Self {
        Self {
            session_id: session_id.into(),
            hook_available: true,
        }
    }

    /// A session no hook reports, under a fresh id of its own.
    pub fn untracked() -> Self {
        Self {
            session_id: new_uuid(),
            hook_available: false,
        }
    }
}

// =====================================================================================
// Reading, the way the fork's convert() loaders work
// =====================================================================================

/// Reads the `groups` object of `PlaybackState.json` (`parsePlaybackState`): a missing or
/// non-object value gives an empty state and a damaged entry is skipped.
fn de_groups<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, GroupProgress>, D::Error> {
    let mut groups = BTreeMap::new();
    if let Value::Object(saved) = Value::deserialize(deserializer)? {
        for (uuid, progress) in saved {
            if let Ok(progress) = serde_json::from_value(progress) {
                groups.insert(uuid, progress);
            }
        }
    }
    Ok(groups)
}

/// A value of a type serde reads, or `None` when it does not parse: a malformed field falls
/// back to its default instead of failing the whole document.
fn parse<T: DeserializeOwned>(value: Option<&Value>) -> Option<T> {
    value.and_then(|value| serde_json::from_value(value.clone()).ok())
}

/// The first of the names whose value `read` accepts (`tryGetValue`): the current name of a
/// field comes first, the ones older versions saved it under after.
fn first<'a, T>(
    data: &'a Map<String, Value>,
    names: &[&str],
    read: impl Fn(&'a Value) -> Option<T>,
) -> Option<T> {
    names
        .iter()
        .find_map(|&name| data.get(name).and_then(&read))
}

/// The children of a node, from the first of the `names` that is an array.
fn children(data: &Map<String, Value>, names: &[&str]) -> serde_json::Result<Vec<PlayableNode>> {
    first(data, names, Value::as_array).map_or_else(
        || Ok(Vec::new()),
        |children| {
            children
                .iter()
                .cloned()
                .map(PlayableNode::from_json)
                .collect()
        },
    )
}

fn new_uuid() -> String {
    Uuid::new_v4().to_string()
}

/// A volume above 1 was saved by a version that used percentages.
fn legacy_volume(volume: f64) -> f64 {
    if volume > 1.0 {
        volume / 100.0
    } else {
        volume
    }
}

/// The keycodes of a JSON array, or `None` when it is not an array or an entry is not a
/// keycode (`Keys.isKeys`).
fn keycodes(value: &Value) -> Option<Vec<u32>> {
    value
        .as_array()?
        .iter()
        .map(|entry| entry.as_u64().and_then(|entry| u32::try_from(entry).ok()))
        .collect()
}

fn string<'a>(data: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    data.get(key).and_then(Value::as_str)
}

fn boolean(data: &Map<String, Value>, key: &str) -> Option<bool> {
    data.get(key).and_then(Value::as_bool)
}

/// Reads `closeAction` and `minimizeToTaskbar`, the answers of the two lists of the window.
///
/// A close of an older version went by the flag of the taskbar as well — with it on, the
/// window minimized on the taskbar and the application was kept, and `minimize`, the third
/// answer a version before this one gave, said just that. The two buttons have their answers
/// of their own now, and a profile read as it was saved says both right: with `tray`, the
/// close keeps the application whatever the flag of the taskbar says of minimizing; with
/// `exit`, the close ends it, and the flag is what the "−" button goes by. `minimize` is read
/// as both answers on, which is what its close and its minimize did. Without a `closeAction`
/// that names one of the two, what the older `minToTray` said of both ways of leaving stands;
/// and without a flag of the taskbar that is a flag, the same one: with it on, a minimize
/// went to the tray too.
fn closing(data: &Map<String, Value>, min_to_tray: bool) -> (CloseAction, bool) {
    let taskbar = || boolean(data, "minimizeToTaskbar").unwrap_or(!min_to_tray);
    match string(data, "closeAction") {
        Some("tray") => (CloseAction::Tray, taskbar()),
        Some("minimize") => (CloseAction::Tray, true),
        Some("exit") => (CloseAction::Exit, taskbar()),
        _ if min_to_tray => (CloseAction::Tray, taskbar()),
        _ => (CloseAction::Exit, taskbar()),
    }
}

fn number(data: &Map<String, Value>, key: &str) -> Option<f64> {
    data.get(key).and_then(Value::as_f64)
}

fn array<'a>(data: &'a Map<String, Value>, key: &str) -> Option<&'a [Value]> {
    data.get(key).and_then(Value::as_array).map(Vec::as_slice)
}

fn object<'a>(data: &'a Map<String, Value>, key: &str) -> Option<&'a Map<String, Value>> {
    data.get(key).and_then(Value::as_object)
}

/// A saved number used as a count or an index: anything but a non-negative integer is 0.
fn index(data: &Map<String, Value>, key: &str) -> usize {
    number(data, key)
        .filter(|value| *value >= 0.0 && value.fract() == 0.0)
        .map_or(0, |value| value as usize)
}

fn numbers(data: &Map<String, Value>, key: &str) -> Vec<f64> {
    array(data, key)
        .map(|values| values.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default()
}

// =====================================================================================
// Writing
// =====================================================================================

/// Writes the fields of [`BaseData`] in the order the fork saves them.
fn write_base<M: SerializeMap>(map: &mut M, base: &BaseData) -> Result<(), M::Error> {
    map.serialize_entry("uuid", &base.uuid)?;
    map.serialize_entry("name", &base.name)?;
    map.serialize_entry("volume", &JsNumber(base.volume))?;
    map.serialize_entry("keys", &base.keys)?;
    Ok(())
}

/// A number printed the way JavaScript prints it: `1`, never `1.0`.
struct JsNumber(f64);

impl Serialize for JsNumber {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // Every integer below 2^53 is exact in an f64; the others keep their float spelling.
        if self.0.is_finite() && self.0.fract() == 0.0 && self.0.abs() < 9007199254740992.0 {
            serializer.serialize_i64(self.0 as i64)
        } else {
            serializer.serialize_f64(self.0)
        }
    }
}

fn serialize_js_number<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    JsNumber(*value).serialize(serializer)
}

fn serialize_js_numbers<S: Serializer>(values: &[f64], serializer: S) -> Result<S::Ok, S::Error> {
    values
        .iter()
        .map(|value| JsNumber(*value))
        .collect::<Vec<_>>()
        .serialize(serializer)
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, path::Path};

    use serde_json::json;

    use super::*;

    /// Serializes the way the fork saves its files: `JSON.stringify(value, undefined, 4)`.
    fn to_pretty_json<T: Serialize>(value: &T) -> String {
        let mut buffer = Vec::new();
        let formatter = serde_json::ser::PrettyFormatter::with_indent(b"    ");
        value
            .serialize(&mut serde_json::Serializer::with_formatter(
                &mut buffer,
                formatter,
            ))
            .unwrap();
        String::from_utf8(buffer).unwrap()
    }

    /// The soundboards of a `Soundboards.json` text.
    fn soundboards(saved: &str) -> Vec<SoundboardData> {
        let file: Value = serde_json::from_str(saved).unwrap();
        serde_json::from_value(file["soundboards"].clone()).unwrap()
    }

    /// The uuid of a soundboard and of every playable inside it.
    fn uuids(board: &SoundboardData) -> Vec<String> {
        fn walk(node: &PlayableNode, out: &mut Vec<String>) {
            out.push(node.uuid().to_owned());
            if let PlayableNode::Group(group) = node {
                for child in &group.children {
                    walk(child, out);
                }
            }
        }
        let mut out = vec![board.base.uuid.clone()];
        for child in &board.children {
            walk(child, &mut out);
        }
        out
    }

    fn progress_view() -> GroupProgressView {
        GroupProgressView {
            group_uuid: "group".to_owned(),
            played_count: 2,
            total_count: 5,
            played_child_uuids: vec!["a".to_owned(), "b".to_owned()],
        }
    }

    /// Adds what the UI gets beyond the saved fields, down the tree: `isGroup` on every node
    /// and `hasSounds` on a soundboard.
    fn add_ui_fields(data: &mut Value, soundboard: bool) {
        let object = data.as_object_mut().unwrap();
        let is_group = object.contains_key("mode");
        let has_sounds = ["sounds", "playables"].iter().any(|key| {
            object
                .get(*key)
                .and_then(Value::as_array)
                .is_some_and(|children| !children.is_empty())
        });
        for key in ["sounds", "playables"] {
            if let Some(children) = object.get_mut(key).and_then(Value::as_array_mut) {
                for child in children {
                    add_ui_fields(child, false);
                }
            }
        }
        object.insert("isGroup".to_owned(), Value::Bool(is_group));
        if soundboard {
            object.insert("hasSounds".to_owned(), Value::Bool(has_sounds));
        }
    }

    /// `Soundboards.json` as the fork writes it.
    const SOUNDBOARDS_JSON: &str = r#"{
    "soundboards": [
        {
            "uuid": "6d1f0c9e-4a3b-4a0e-9a3d-2f0b1c8f5e21",
            "name": "Default",
            "volume": 1,
            "keys": [],
            "linkedFolder": "D:\\Sounds",
            "sounds": [
                {
                    "uuid": "0b1f2c3d-5e6f-4a7b-8c9d-0e1f2a3b4c5d",
                    "name": "Airhorn",
                    "volume": 0.8,
                    "keys": [
                        29,
                        57
                    ],
                    "path": "D:\\Sounds\\airhorn.mp3"
                },
                {
                    "uuid": "7a8b9c0d-1e2f-4a3b-9c5d-6e7f8a9b0c1d",
                    "name": "Reactions",
                    "volume": 1,
                    "keys": [],
                    "playables": [
                        {
                            "uuid": "2c3d4e5f-6a7b-4c8d-9e0f-1a2b3c4d5e6f",
                            "name": "Applause",
                            "volume": 0.5,
                            "keys": [],
                            "path": "D:\\Sounds\\applause.wav"
                        },
                        {
                            "uuid": "3d4e5f6a-7b8c-4d9e-af01-b2c3d4e5f6a7",
                            "name": "Drum roll",
                            "volume": 1,
                            "keys": [
                                42,
                                60
                            ],
                            "playables": [],
                            "mode": "shuffle",
                            "busyPolicy": "skipWhenPlaying"
                        }
                    ],
                    "mode": "sequence",
                    "busyPolicy": "app"
                }
            ]
        },
        {
            "uuid": "9b0c1d2e-3f4a-4b5c-8d6e-7f8a9b0c1d2e",
            "name": "Quiet",
            "volume": 0.35,
            "keys": [
                88
            ],
            "linkedFolder": null,
            "sounds": []
        }
    ]
}"#;

    /// `Settings.json` as the fork writes it: it has no `locale` yet.
    const SETTINGS_JSON: &str = r#"{
    "minToTray": false,
    "mainDevice": "default",
    "secondaryDevice": "{0.0.0.00000000}.{1a2b3c4d-5e6f-4a7b}",
    "mainDeviceVolume": 1,
    "secondaryDeviceVolume": 0.5,
    "selectedSoundboard": 2,
    "latestLogViewed": 5,
    "showSoundDragTutorial": false,
    "soundsLocation": "D:\\Sounds",
    "pttKeys": [
        29,
        57
    ],
    "processKeysOnRelease": true,
    "windowSize": [
        1200,
        800
    ],
    "windowPosition": [
        120,
        80
    ],
    "windowIsMaximized": false,
    "quickActionKeys": {
        "stopSounds": [
            57
        ],
        "toggleKeybinds": [
            42,
            75
        ]
    },
    "quickActionStates": {
        "stopSounds": false,
        "playRandomSound": false,
        "toggleKeybinds": true,
        "toggleSoundOverlap": false,
        "toggleSoundLooping": true
    }
}"#;

    /// `PlaybackState.json` as the fork writes it.
    const PLAYBACK_STATE_JSON: &str = r#"{
    "groups": {
        "0f1e2d3c-4b5a-4968-8776-655443322110": {
            "mode": "shuffle",
            "childUuids": [
                "a",
                "b",
                "c",
                "d",
                "e"
            ],
            "sequenceIndex": -1,
            "shuffleOrder": [
                "c",
                "a",
                "e",
                "b",
                "d"
            ],
            "shuffleIndex": 3,
            "lastChoiceUuid": "e"
        },
        "11112233-4455-4667-8888-99aabbccddee": {
            "mode": "sequence",
            "childUuids": [
                "a",
                "b"
            ],
            "sequenceIndex": 0,
            "shuffleOrder": [],
            "shuffleIndex": 0,
            "lastChoiceUuid": null
        }
    }
}"#;

    #[test]
    fn saved_soundboards_round_trip() {
        let boards = soundboards(SOUNDBOARDS_JSON);
        assert_eq!(boards.len(), 2);

        let default = &boards[0];
        assert_eq!(default.base.uuid, "6d1f0c9e-4a3b-4a0e-9a3d-2f0b1c8f5e21");
        assert_eq!(
            default.linked_folder.as_deref(),
            Some(Path::new("D:\\Sounds"))
        );
        assert!(default.has_sounds());

        // The kind of a node follows the fork's rule: a node with children and a mode is a
        // group, everything else is a sound.
        let [airhorn, reactions, ..] = default.children.as_slice() else {
            unreachable!("the fixture has two children");
        };
        let PlayableNode::Sound(airhorn) = airhorn else {
            panic!("a node with a path is a sound");
        };
        assert_eq!(airhorn.base.uuid, "0b1f2c3d-5e6f-4a7b-8c9d-0e1f2a3b4c5d");
        assert_eq!(airhorn.base.name, "Airhorn");
        assert_eq!(airhorn.base.keys, [29, 57]);
        assert_eq!(airhorn.base.volume, 0.8);
        assert_eq!(airhorn.path, PathBuf::from("D:\\Sounds\\airhorn.mp3"));

        let PlayableNode::Group(reactions) = reactions else {
            panic!("a node with playables and a mode is a group");
        };
        assert_eq!(reactions.base.uuid, "7a8b9c0d-1e2f-4a3b-9c5d-6e7f8a9b0c1d");
        assert_eq!(reactions.mode, GroupMode::Sequence);
        assert_eq!(reactions.busy_policy, GroupBusyPolicy::App);
        assert_eq!(reactions.progress, None);
        assert_eq!(reactions.children.len(), 2);
        let PlayableNode::Group(drum_roll) = &reactions.children[1] else {
            panic!("groups nest");
        };
        assert_eq!(drum_roll.mode, GroupMode::Shuffle);
        assert_eq!(drum_roll.busy_policy, GroupBusyPolicy::SkipWhenPlaying);
        assert_eq!(drum_roll.base.keys, [42, 60]);
        assert!(drum_roll.children.is_empty());

        let quiet = &boards[1];
        assert_eq!(quiet.base.volume, 0.35);
        assert_eq!(quiet.base.keys, [88]);
        assert_eq!(quiet.linked_folder, None);
        assert!(!quiet.has_sounds());

        // Writing gives every saved field back, in the saved shape, with the UI fields added.
        let mut expected: Value = serde_json::from_str(SOUNDBOARDS_JSON).unwrap();
        for soundboard in expected["soundboards"].as_array_mut().unwrap() {
            add_ui_fields(soundboard, true);
        }
        assert_eq!(
            serde_json::to_value(json!({ "soundboards": boards })).unwrap(),
            expected
        );
    }

    #[test]
    fn a_node_is_written_in_the_saved_shape() {
        let sound = PlayableNode::Sound(SoundData {
            base: BaseData {
                uuid: "u".to_owned(),
                name: "Airhorn".to_owned(),
                volume: 1.0,
                keys: vec![29, 57],
            },
            path: PathBuf::from("D:\\Sounds\\airhorn.mp3"),
        });
        // The fields in the order of the fork, its number spelling, and `isGroup` last.
        assert_eq!(
            serde_json::to_string(&sound).unwrap(),
            r#"{"uuid":"u","name":"Airhorn","volume":1,"keys":[29,57],"path":"D:\\Sounds\\airhorn.mp3","isGroup":false}"#
        );

        // A group carries `progress` only when the engine reported one.
        let mut group = GroupData {
            base: BaseData::new("Reactions"),
            children: vec![sound],
            mode: GroupMode::Shuffle,
            busy_policy: GroupBusyPolicy::SkipWhenPlaying,
            progress: None,
        };
        let written = serde_json::to_value(PlayableNode::Group(group.clone())).unwrap();
        assert_eq!(written.get("progress"), None);
        assert_eq!(written["isGroup"], json!(true));
        assert_eq!(written["playables"].as_array().unwrap().len(), 1);

        group.progress = Some(progress_view());
        let written = serde_json::to_value(PlayableNode::Group(group)).unwrap();
        assert_eq!(
            written["progress"],
            json!({ "groupUuid": "group", "playedCount": 2, "totalCount": 5, "playedChildUuids": ["a", "b"] })
        );
    }

    #[test]
    fn nodes_accept_what_the_ui_sends() {
        let node: PlayableNode = serde_json::from_value(json!({
            "uuid": "sound", "name": "Airhorn", "path": "D:\\Sounds\\airhorn.mp3",
            "keys": [29, 57], "volume": 0.8, "isGroup": false
        }))
        .unwrap();
        let PlayableNode::Sound(sound) = &node else {
            panic!("isGroup says it is a sound");
        };
        assert_eq!(sound.path, PathBuf::from("D:\\Sounds\\airhorn.mp3"));

        // A group the UI sends has no children, they are loaded on demand: `isGroup` says
        // what it is, and `progress` is what the engine last reported.
        let node: PlayableNode = serde_json::from_value(json!({
            "uuid": "group", "name": "Reactions", "mode": "shuffle", "busyPolicy": "skipWhenPlaying",
            "keys": [], "volume": 1, "isGroup": true,
            "progress": {
                "groupUuid": "group", "playedCount": 2, "totalCount": 5, "playedChildUuids": ["a", "b"]
            }
        }))
        .unwrap();
        let PlayableNode::Group(group) = &node else {
            panic!("isGroup says it is a group");
        };
        assert!(group.children.is_empty());
        assert_eq!(group.mode, GroupMode::Shuffle);
        assert_eq!(group.busy_policy, GroupBusyPolicy::SkipWhenPlaying);
        assert_eq!(group.progress, Some(progress_view()));
        assert!(node.is_group());
        assert_eq!(node.uuid(), "group");
        assert!(node.keys().is_empty());

        // `isGroup` wins over the shape of the node.
        let node: PlayableNode = serde_json::from_value(json!({
            "uuid": "x", "name": "x", "keys": [], "volume": 1, "isGroup": false,
            "playables": [], "mode": "random"
        }))
        .unwrap();
        assert!(matches!(node, PlayableNode::Sound(_)));

        // Children under `children` are accepted too.
        let node: PlayableNode = serde_json::from_value(json!({
            "uuid": "g", "name": "g", "keys": [], "volume": 1, "isGroup": true, "mode": "combine",
            "children": [ { "uuid": "c", "name": "c", "path": "c.mp3", "keys": [], "volume": 1 } ]
        }))
        .unwrap();
        let PlayableNode::Group(group) = &node else {
            panic!("a group");
        };
        assert_eq!(group.children.len(), 1);

        // The base fields of any node are reached the same way.
        let mut node = node;
        node.base_mut().volume = 0.25;
        node.base_mut().keys.push(59);
        assert_eq!(node.base().volume, 0.25);
        assert_eq!(node.keys(), [59]);
    }

    #[test]
    fn soundboards_without_uuids_get_their_own_and_keep_them() {
        // The save format of the versions before uuids (tests/persistence.test.js).
        let board: SoundboardData = serde_json::from_value(json!({
            "name": "Default", "volume": 1, "keys": [], "linkedFolder": null,
            "sounds": [
                { "name": "Applause", "volume": 1, "keys": [], "path": "C:/audio/Applause.mp3" },
                {
                    "name": "Reactions", "volume": 1, "keys": [], "mode": "shuffle", "busyPolicy": "app",
                    "playables": [
                        { "name": "Drum roll", "volume": 0.5, "keys": [42], "path": "C:/audio/Drum roll.mp3" }
                    ]
                }
            ]
        }))
        .unwrap();
        let [applause, reactions, ..] = board.children.as_slice() else {
            unreachable!("the fixture has two children");
        };
        assert!(!applause.is_group());
        assert!(reactions.is_group());

        // Every node gets a uuid of its own, and it is the one the next start finds again.
        let saved_uuids = uuids(&board);
        assert_eq!(saved_uuids.len(), 4);
        let unique: BTreeSet<&String> = saved_uuids.iter().collect();
        assert_eq!(unique.len(), 4);
        assert!(saved_uuids
            .iter()
            .all(|uuid| Uuid::parse_str(uuid).is_ok_and(|uuid| uuid.get_version_num() == 4)));

        let reloaded: SoundboardData =
            serde_json::from_str(&serde_json::to_string(&board).unwrap()).unwrap();
        assert_eq!(uuids(&reloaded), saved_uuids);
        assert_eq!(reloaded, board);
    }

    #[test]
    fn older_formats_are_read() {
        // A sound of a version that had `shortcut`, `url` and volumes in percent.
        let node: PlayableNode = serde_json::from_value(json!({
            "name": "Boom", "shortcut": [29, 32], "url": "C:/audio/boom.mp3", "volume": 75
        }))
        .unwrap();
        let PlayableNode::Sound(sound) = &node else {
            panic!("no children and no mode: a sound");
        };
        assert_eq!(sound.base.keys, [29, 32]);
        assert_eq!(sound.path, PathBuf::from("C:/audio/boom.mp3"));
        assert_eq!(sound.base.volume, 0.75);

        // The current names win over the old ones, and a volume of 1 is not one percent.
        let node: PlayableNode = serde_json::from_value(json!({
            "uuid": "s", "name": "Boom", "keys": [57], "shortcut": [29],
            "path": "C:/new.mp3", "url": "C:/old.mp3", "volume": 1
        }))
        .unwrap();
        let PlayableNode::Sound(sound) = &node else {
            panic!("a sound");
        };
        assert_eq!(sound.base.uuid, "s");
        assert_eq!(sound.base.keys, [57]);
        assert_eq!(sound.path, PathBuf::from("C:/new.mp3"));
        assert_eq!(sound.base.volume, 1.0);

        // A soundboard that keeps its children under `playables`, which the fork reads too.
        let board: SoundboardData = serde_json::from_value(json!({
            "uuid": "b", "name": "b", "volume": 1, "keys": [],
            "playables": [ { "name": "s", "path": "C:/s.mp3" } ]
        }))
        .unwrap();
        assert_eq!(board.children.len(), 1);
    }

    #[test]
    fn malformed_fields_fall_back_to_defaults() {
        let node: PlayableNode = serde_json::from_value(json!({
            "uuid": "", "name": 5, "volume": "loud", "keys": [29, "x", 57], "path": null
        }))
        .unwrap();
        let PlayableNode::Sound(sound) = &node else {
            panic!("a sound");
        };
        // An empty uuid is as good as none: the node gets a fresh one.
        assert!(!sound.base.uuid.is_empty());
        assert_eq!(sound.base.name, MISSING_NAME);
        assert_eq!(sound.base.volume, 1.0);
        // A list with an entry that is not a keycode is no hotkey.
        assert!(sound.base.keys.is_empty());
        assert_eq!(sound.path, PathBuf::from("?"));

        let node: PlayableNode = serde_json::from_value(json!({
            "uuid": "g", "name": "g", "volume": 1, "keys": [], "playables": [],
            "mode": "weighted", "busyPolicy": 12, "progress": "broken"
        }))
        .unwrap();
        let PlayableNode::Group(group) = &node else {
            panic!("children and a mode: a group");
        };
        assert_eq!(group.mode, GroupMode::Sequence);
        assert_eq!(group.busy_policy, GroupBusyPolicy::App);
        assert_eq!(group.progress, None);

        let board: SoundboardData = serde_json::from_value(json!({
            "uuid": "b", "name": "b", "volume": 1, "keys": [], "linkedFolder": 42
        }))
        .unwrap();
        assert_eq!(board.linked_folder, None);
    }

    #[test]
    fn a_node_that_is_not_an_object_is_an_error() {
        for broken in [json!("sound"), json!(null), json!([]), json!(3)] {
            assert!(
                serde_json::from_value::<PlayableNode>(broken.clone()).is_err(),
                "{broken}"
            );
        }
    }

    #[test]
    fn settings_round_trip_from_the_saved_format() {
        let settings: SettingsData = serde_json::from_str(SETTINGS_JSON).unwrap();
        assert_eq!(
            settings,
            SettingsData {
                close_action: CloseAction::Exit,
                minimize_to_taskbar: true,
                start_on_windows_login: false,
                start_minimized_to_tray: false,
                main_device: "default".to_owned(),
                secondary_device: "{0.0.0.00000000}.{1a2b3c4d-5e6f-4a7b}".to_owned(),
                main_device_volume: 1.0,
                secondary_device_volume: 0.5,
                selected_soundboard: 2,
                selected_soundboard_uuid: None,
                latest_log_viewed: 5,
                show_sound_drag_tutorial: false,
                sounds_location: PathBuf::from("D:\\Sounds"),
                ptt_keys: vec![29, 57],
                process_keys_on_release: true,
                window_size: vec![1200.0, 800.0],
                window_position: vec![120.0, 80.0],
                window_is_maximized: false,
                quick_action_keys: BTreeMap::from([
                    (ActionName::StopSounds, vec![57]),
                    (ActionName::ToggleKeybinds, vec![42, 75]),
                ]),
                quick_action_states: BTreeMap::from([
                    (ActionName::StopSounds, false),
                    (ActionName::PlayRandomSound, false),
                    (ActionName::ToggleKeybinds, true),
                    (ActionName::ToggleSoundOverlap, false),
                    (ActionName::ToggleSoundLooping, true),
                ]),
                locale: Locale::En,
                theme: Theme::Dark,
                zoom_factor: 1.0,
                updates: UpdateSettings::default(),
            }
        );
        assert!(settings.action_is_on(ActionName::ToggleSoundLooping));
        assert!(!settings.action_is_on(ActionName::StopSounds));
        assert!(!settings.action_is_on(ActionName::ToggleSoundOverlap));
    }

    #[test]
    fn a_new_profile_starts_with_the_answers_of_the_table() {
        // `docs/roadmaps/07-startup-and-window.md`: the × leaves the application in its tray,
        // the "−" minimizes on the taskbar, and neither way of starting with Windows is on.
        let fresh = SettingsData::default();
        assert_eq!(fresh.close_action, CloseAction::Tray);
        assert!(fresh.minimize_to_taskbar);
        assert!(!fresh.start_on_windows_login);
        assert!(!fresh.start_minimized_to_tray);
        // Of what is on, only what is not the default is worth a line: a profile that has
        // neither way of starting with Windows on carries no line of them.
        let saved = to_pretty_json(&fresh);
        assert!(!saved.contains("startOnWindowsLogin"), "{saved}");
        assert!(!saved.contains("startMinimizedToTray"), "{saved}");
    }

    #[test]
    fn the_ways_of_starting_with_windows_are_read_and_kept() {
        // A profile of an older version has neither: both ways are off.
        let settings: SettingsData = serde_json::from_str(SETTINGS_JSON).unwrap();
        assert!(!settings.start_on_windows_login);
        assert!(!settings.start_minimized_to_tray);

        // What the window saved comes back as it went, and a way that is on is worth a line.
        let settings: SettingsData = serde_json::from_value(json!({
            "startOnWindowsLogin": true, "startMinimizedToTray": true
        }))
        .unwrap();
        assert!(settings.start_on_windows_login);
        assert!(settings.start_minimized_to_tray);
        let saved = to_pretty_json(&settings);
        assert!(saved.contains("\"startOnWindowsLogin\": true"), "{saved}");
        assert!(saved.contains("\"startMinimizedToTray\": true"), "{saved}");

        // A saved way of starting that is not a flag is off, like any field of the wrong type.
        let settings: SettingsData =
            serde_json::from_value(json!({ "startOnWindowsLogin": "yes" })).unwrap();
        assert!(!settings.start_on_windows_login);
    }

    #[test]
    fn the_zoom_is_read_from_the_profile_and_saved_unless_it_is_the_one_a_window_starts_with() {
        // A profile of the fork has no zoom: it is at 100%, and is saved as it was.
        let settings: SettingsData = serde_json::from_str(SETTINGS_JSON).unwrap();
        assert_eq!(settings.zoom_factor, DEFAULT_ZOOM);
        assert!(!to_pretty_json(&settings).contains("zoomFactor"));

        let zoomed = SETTINGS_JSON.replace(
            "\"minToTray\": false,",
            "\"minToTray\": false,\n    \"zoomFactor\": 1.5,",
        );
        let settings: SettingsData = serde_json::from_str(&zoomed).unwrap();
        assert_eq!(settings.zoom_factor, 1.5);
        // Saved as a number JavaScript prints it, before the updates schedule
        // that came with the updates road map 09.
        assert!(to_pretty_json(&settings).contains("\"zoomFactor\": 1.5"));

        // One outside the range of the window is brought to its nearest end, and what is no
        // number is 100%.
        for (saved, read) in [
            (json!(9), MAX_ZOOM),
            (json!(0.01), MIN_ZOOM),
            (json!("big"), DEFAULT_ZOOM),
        ] {
            let settings: SettingsData =
                serde_json::from_value(json!({ "zoomFactor": saved })).unwrap();
            assert_eq!(settings.zoom_factor, read, "{saved}");
        }
    }

    #[test]
    fn settings_without_locale_are_english() {
        // The schedule of the update checks, saved after the fields the fork
        // had, with the defaults of a profile that never named it.
        const UPDATES_TAIL: &str = ",\n    \"updates\": {\n        \"startupCheckEnabled\": true,\n        \"periodicCheckEnabled\": false,\n        \"checkIntervalDays\": 1\n    }\n}";

        let settings: SettingsData = serde_json::from_str(SETTINGS_JSON).unwrap();
        assert_eq!(settings.locale, Locale::En);
        assert_eq!(settings.theme, Theme::Dark);

        // Saving translates `minToTray` into the two settings that replaced it, adds the
        // locale and the theme fields, and the updates schedule after them, and changes
        // nothing else.
        let translated = SETTINGS_JSON.replace(
            "    \"minToTray\": false,\n",
            "    \"closeAction\": \"exit\",\n    \"minimizeToTaskbar\": true,\n",
        );
        let end = translated.trim_end().strip_suffix('}').unwrap().trim_end();
        assert_eq!(
            to_pretty_json(&settings),
            format!("{end},\n    \"locale\": \"en\",\n    \"theme\": \"dark\"{UPDATES_TAIL}")
        );

        // A profile of this version comes out byte for byte as it went in.
        let russian = translated.replace(
            "\n}",
            &format!(",\n    \"locale\": \"ru\",\n    \"theme\": \"light\"{UPDATES_TAIL}"),
        );
        let settings: SettingsData = serde_json::from_str(&russian).unwrap();
        assert_eq!(settings.locale, Locale::Ru);
        assert_eq!(settings.theme, Theme::Light);
        assert_eq!(to_pretty_json(&settings), russian);

        // A value that is not known is English.
        for unknown in [
            json!({ "locale": "de" }),
            json!({ "locale": "RU" }),
            json!({ "locale": 7 }),
        ] {
            assert_eq!(
                serde_json::from_value::<SettingsData>(unknown)
                    .unwrap()
                    .locale,
                Locale::En
            );
        }
    }

    #[test]
    fn theme_defaults_to_dark_and_a_known_value_round_trips() {
        // A profile of an older version has no theme.
        let settings: SettingsData = serde_json::from_str(SETTINGS_JSON).unwrap();
        assert_eq!(settings.theme, Theme::Dark);

        // A value that is not known is dark.
        for unknown in [
            json!({ "theme": "system" }),
            json!({ "theme": "LIGHT" }),
            json!({ "theme": 7 }),
            json!({ "theme": null }),
        ] {
            assert_eq!(
                serde_json::from_value::<SettingsData>(unknown)
                    .unwrap()
                    .theme,
                Theme::Dark
            );
        }

        // What the window saves is what comes back.
        let light: SettingsData = serde_json::from_value(json!({ "theme": "light" })).unwrap();
        assert_eq!(light.theme, Theme::Light);
        assert_eq!(serde_json::to_value(light.theme).unwrap(), "light");
        assert_eq!(serde_json::to_value(Theme::Dark).unwrap(), "dark");
    }

    #[test]
    fn quick_actions_of_older_versions_migrate() {
        // Before quick actions existed, the flags and the hotkeys had names of their own.
        let settings: SettingsData = serde_json::from_value(json!({
            "mainDeviceVolume": 80,
            "secondaryDeviceVolume": 100,
            "enableKeybinds": false,
            "overlapSounds": false,
            "enableKeybindsKeys": [42, 75],
            "stopSoundsKeys": [57],
            "randomSoundKeys": [59]
        }))
        .unwrap();
        assert_eq!(
            settings,
            SettingsData {
                main_device_volume: 0.8,
                // A profile of an older version says nothing of the taskbar, and the
                // `minToTray` it does not say either stood for the tray: a minimize went
                // there, whatever a new profile's default is.
                minimize_to_taskbar: false,
                quick_action_keys: BTreeMap::from([
                    (ActionName::ToggleKeybinds, vec![42, 75]),
                    (ActionName::StopSounds, vec![57]),
                    (ActionName::PlayRandomSound, vec![59]),
                ]),
                quick_action_states: BTreeMap::from([
                    (ActionName::StopSounds, false),
                    (ActionName::PlayRandomSound, false),
                    (ActionName::ToggleKeybinds, false),
                    (ActionName::ToggleSoundOverlap, false),
                    (ActionName::ToggleSoundLooping, false),
                ]),
                ..SettingsData::default()
            }
        );

        // Like in the fork, an old name wins over the current field when both are saved.
        let settings: SettingsData = serde_json::from_value(json!({
            "quickActionStates": { "toggleKeybinds": true },
            "quickActionKeys": { "toggleKeybinds": [29] },
            "enableKeybinds": false,
            "enableKeybindsKeys": [42]
        }))
        .unwrap();
        assert!(!settings.action_is_on(ActionName::ToggleKeybinds));
        assert_eq!(
            settings.quick_action_keys[&ActionName::ToggleKeybinds],
            [42]
        );
    }

    #[test]
    fn sound_overlap_is_off_unless_the_profile_turns_it_on() {
        // A new profile has the overlap off.
        let fresh = SettingsData::default();
        assert!(!fresh.action_is_on(ActionName::ToggleSoundOverlap));
        assert!(fresh.action_is_on(ActionName::ToggleKeybinds));

        // A flags object without the action, as a version before it saved, has it off too.
        let without: SettingsData = serde_json::from_value(json!({
            "quickActionStates": { "toggleKeybinds": true }
        }))
        .unwrap();
        assert!(without.action_is_on(ActionName::ToggleKeybinds));
        assert!(!without.action_is_on(ActionName::ToggleSoundOverlap));

        // An explicit answer is kept either way, also under the name of the older versions.
        for (saved, expected) in [(true, true), (false, false)] {
            let current: SettingsData = serde_json::from_value(json!({
                "quickActionStates": { "toggleSoundOverlap": saved }
            }))
            .unwrap();
            assert_eq!(
                current.action_is_on(ActionName::ToggleSoundOverlap),
                expected
            );

            let old_name: SettingsData =
                serde_json::from_value(json!({ "overlapSounds": saved })).unwrap();
            assert_eq!(
                old_name.action_is_on(ActionName::ToggleSoundOverlap),
                expected
            );
        }
    }

    #[test]
    fn min_to_tray_of_an_older_version_says_both_ways_of_leaving() {
        // With it on, both the close and the minimize went to the tray.
        let to_tray: SettingsData = serde_json::from_value(json!({ "minToTray": true })).unwrap();
        assert_eq!(to_tray.close_action, CloseAction::Tray);
        assert!(!to_tray.minimize_to_taskbar);

        // With it off, a close ended the application and a minimize was a plain one.
        let no_tray: SettingsData = serde_json::from_value(json!({ "minToTray": false })).unwrap();
        assert_eq!(no_tray.close_action, CloseAction::Exit);
        assert!(no_tray.minimize_to_taskbar);

        // What the new settings say wins over what the old one did.
        let explicit: SettingsData = serde_json::from_value(json!({
            "minToTray": true, "closeAction": "exit", "minimizeToTaskbar": true
        }))
        .unwrap();
        assert_eq!(explicit.close_action, CloseAction::Exit);
        assert!(explicit.minimize_to_taskbar);

        // A value that is not one of the two falls back on `minToTray` as well.
        let broken: SettingsData =
            serde_json::from_value(json!({ "minToTray": false, "closeAction": "boom" })).unwrap();
        assert_eq!(broken.close_action, CloseAction::Exit);
        assert!(broken.minimize_to_taskbar);
    }

    #[test]
    fn a_close_that_minimized_is_both_flags_on_and_the_flag_of_the_taskbar_survives_the_answers() {
        // `minimize`, the third answer a version before this one gave: the window minimized on
        // the taskbar, the application kept — whatever else the profile says of the taskbar.
        for saved in [
            json!({ "closeAction": "minimize" }),
            json!({ "closeAction": "minimize", "minimizeToTaskbar": false }),
            json!({ "closeAction": "minimize", "minToTray": false, "minimizeToTaskbar": false }),
        ] {
            let settings: SettingsData = serde_json::from_value(saved.clone()).unwrap();
            assert_eq!(settings.close_action, CloseAction::Tray, "{saved}");
            assert!(settings.minimize_to_taskbar, "{saved}");
        }
        // Saved from then on as the two flags, which read the same again.
        let settings: SettingsData =
            serde_json::from_value(json!({ "closeAction": "minimize" })).unwrap();
        let saved = serde_json::to_value(&settings).unwrap();
        assert_eq!(saved["closeAction"], "tray");
        assert_eq!(saved["minimizeToTaskbar"], true);
        assert_eq!(
            serde_json::from_value::<SettingsData>(saved).unwrap(),
            settings
        );

        // With the tray, the saved flag of the taskbar says what becomes of the window: both
        // of its answers are the profile's, and neither is written over.
        for taskbar in [true, false] {
            let settings: SettingsData = serde_json::from_value(json!({
                "closeAction": "tray", "minimizeToTaskbar": taskbar
            }))
            .unwrap();
            assert_eq!(settings.close_action, CloseAction::Tray);
            assert_eq!(settings.minimize_to_taskbar, taskbar);
            assert_eq!(
                serde_json::to_value(&settings).unwrap()["minimizeToTaskbar"],
                taskbar
            );
        }

        // With the end, the flag is kept as it was saved — until the close keeps the application
        // again: the "−" button goes by it meanwhile.
        for taskbar in [true, false] {
            let settings: SettingsData = serde_json::from_value(json!({
                "closeAction": "exit", "minimizeToTaskbar": taskbar
            }))
            .unwrap();
            assert_eq!(settings.close_action, CloseAction::Exit);
            assert_eq!(settings.minimize_to_taskbar, taskbar);
            assert_eq!(
                serde_json::to_value(&settings).unwrap()["minimizeToTaskbar"],
                taskbar
            );
            // The tray chosen again, over the same profile: the flag that was kept says what
            // becomes of the window.
            let kept = serde_json::to_value(&settings).unwrap();
            let mut back = kept.as_object().unwrap().clone();
            back.insert("closeAction".to_owned(), json!("tray"));
            let settings: SettingsData = serde_json::from_value(Value::Object(back)).unwrap();
            assert_eq!(settings.close_action, CloseAction::Tray);
            assert_eq!(settings.minimize_to_taskbar, taskbar);
        }
    }

    #[test]
    fn malformed_settings_fall_back_to_defaults() {
        let settings: SettingsData = serde_json::from_value(json!({
            "minToTray": "yes",
            "closeAction": 42,
            "mainDevice": 1,
            "selectedSoundboard": -1,
            "latestLogViewed": 1.5,
            "soundsLocation": null,
            "pttKeys": [29, "x"],
            "windowSize": "big",
            "windowPosition": [1, "y", 2.5],
            "quickActionKeys": {
                "stopSounds": "x",
                "toggleKeybinds": [42],
                "playNoises": [1],
                "toggleSoundLooping": [1, "x"]
            },
            "quickActionStates": { "stopSounds": "on", "toggleKeybinds": false, "playNoises": true }
        }))
        .unwrap();
        // Both broken settings fall back on what `minToTray` said, and that one is broken too:
        // a new profile's answers, which are the tray and the tray for a minimize.
        assert_eq!(settings.close_action, CloseAction::Tray);
        assert!(!settings.minimize_to_taskbar);
        assert_eq!(settings.main_device, "default");
        assert_eq!(settings.selected_soundboard, 0);
        assert_eq!(settings.latest_log_viewed, 0);
        assert_eq!(settings.sounds_location, PathBuf::new());
        assert!(settings.ptt_keys.is_empty());
        assert!(settings.window_size.is_empty());
        assert_eq!(settings.window_position, [1.0, 2.5]);
        // Only the known actions with a value of the right type make it in.
        assert_eq!(
            settings.quick_action_keys,
            BTreeMap::from([(ActionName::ToggleKeybinds, vec![42])])
        );
        assert_eq!(
            settings.quick_action_states,
            BTreeMap::from([(ActionName::ToggleKeybinds, false)])
        );
        assert!(!settings.action_is_on(ActionName::ToggleSoundOverlap));

        // Without a usable flags object, a profile has the flags of a new one.
        for broken in [
            json!({ "quickActionStates": null }),
            json!({ "quickActionStates": [] }),
            json!({ "quickActionStates": "on" }),
        ] {
            assert_eq!(
                serde_json::from_value::<SettingsData>(broken)
                    .unwrap()
                    .quick_action_states,
                SettingsData::default().quick_action_states
            );
        }

        // A file that is not an object at all is a new profile.
        for broken in [json!(null), json!([]), json!(3), json!("{}")] {
            assert_eq!(
                serde_json::from_value::<SettingsData>(broken).unwrap(),
                SettingsData::default()
            );
        }
    }

    #[test]
    fn playback_state_round_trips_byte_for_byte() {
        let state: PlaybackStateData = serde_json::from_str(PLAYBACK_STATE_JSON).unwrap();
        assert_eq!(state.groups.len(), 2);
        assert_eq!(
            state.groups["0f1e2d3c-4b5a-4968-8776-655443322110"],
            GroupProgress {
                mode: GroupMode::Shuffle,
                child_uuids: ["a", "b", "c", "d", "e"].map(String::from).to_vec(),
                sequence_index: -1,
                shuffle_order: ["c", "a", "e", "b", "d"].map(String::from).to_vec(),
                shuffle_index: 3,
                last_choice_uuid: Some("e".to_owned()),
            }
        );
        assert_eq!(
            state.groups["11112233-4455-4667-8888-99aabbccddee"],
            GroupProgress {
                mode: GroupMode::Sequence,
                child_uuids: vec!["a".to_owned(), "b".to_owned()],
                sequence_index: 0,
                shuffle_order: Vec::new(),
                shuffle_index: 0,
                last_choice_uuid: None,
            }
        );

        // Nothing is added, dropped or reordered: the file comes out as it went in.
        assert_eq!(to_pretty_json(&state), PLAYBACK_STATE_JSON);
    }

    #[test]
    fn playback_state_drops_damaged_entries() {
        let state: PlaybackStateData = serde_json::from_value(json!({
            "groups": {
                "ok": {
                    "mode": "first", "childUuids": ["a"], "sequenceIndex": -1,
                    "shuffleOrder": [], "shuffleIndex": 0, "lastChoiceUuid": "a"
                },
                "unknown mode": {
                    "mode": "weighted", "childUuids": [], "sequenceIndex": -1,
                    "shuffleOrder": [], "shuffleIndex": 0, "lastChoiceUuid": null
                },
                "no children": {
                    "mode": "first", "sequenceIndex": -1, "shuffleOrder": [], "shuffleIndex": 0,
                    "lastChoiceUuid": null
                },
                "negative position": {
                    "mode": "shuffle", "childUuids": [], "sequenceIndex": -1, "shuffleOrder": [],
                    "shuffleIndex": -1, "lastChoiceUuid": null
                },
                "broken choice": {
                    "mode": "first", "childUuids": [], "sequenceIndex": -1, "shuffleOrder": [],
                    "shuffleIndex": 0, "lastChoiceUuid": 7
                },
                "not an object": 3
            }
        }))
        .unwrap();
        assert_eq!(state.groups.len(), 1);
        assert_eq!(
            state.groups["ok"],
            GroupProgress {
                mode: GroupMode::First,
                child_uuids: vec!["a".to_owned()],
                sequence_index: -1,
                shuffle_order: Vec::new(),
                shuffle_index: 0,
                last_choice_uuid: Some("a".to_owned()),
            }
        );

        // Without the object, or with something else in its place, the state is empty.
        for broken in [
            json!({}),
            json!({ "groups": null }),
            json!({ "groups": [] }),
            json!({ "groups": "none" }),
        ] {
            assert_eq!(
                serde_json::from_value::<PlaybackStateData>(broken).unwrap(),
                PlaybackStateData::default()
            );
        }
    }

    #[test]
    fn enums_use_the_wire_names_of_the_fork() {
        for (mode, name) in [
            (GroupMode::Sequence, "sequence"),
            (GroupMode::Random, "random"),
            (GroupMode::First, "first"),
            (GroupMode::Combine, "combine"),
            (GroupMode::Shuffle, "shuffle"),
        ] {
            assert_eq!(serde_json::to_value(mode).unwrap(), name);
            assert_eq!(
                serde_json::from_value::<GroupMode>(json!(name)).unwrap(),
                mode
            );
        }
        for (policy, name) in [
            (GroupBusyPolicy::App, "app"),
            (GroupBusyPolicy::SkipWhenPlaying, "skipWhenPlaying"),
        ] {
            assert_eq!(serde_json::to_value(policy).unwrap(), name);
            assert_eq!(
                serde_json::from_value::<GroupBusyPolicy>(json!(name)).unwrap(),
                policy
            );
        }
        for (locale, name) in [(Locale::En, "en"), (Locale::Ru, "ru")] {
            assert_eq!(locale.as_str(), name);
            assert_eq!(serde_json::to_value(locale).unwrap(), name);
            assert_eq!(
                serde_json::from_value::<Locale>(json!(name)).unwrap(),
                locale
            );
        }
        for (theme, name) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
            assert_eq!(theme.as_str(), name);
            assert_eq!(serde_json::to_value(theme).unwrap(), name);
            assert_eq!(serde_json::from_value::<Theme>(json!(name)).unwrap(), theme);
        }
        // An action is its name, the key it has in the saved quick action objects.
        for action in ActionName::ALL {
            assert_eq!(serde_json::to_value(action).unwrap(), action.as_str());
            assert_eq!(
                serde_json::from_value::<ActionName>(json!(action.as_str())).unwrap(),
                action
            );
        }
        assert_eq!(
            ActionName::ALL.map(ActionName::as_str),
            [
                "stopSounds",
                "playRandomSound",
                "toggleKeybinds",
                "toggleSoundOverlap",
                "toggleSoundLooping"
            ]
        );
        assert!(ActionName::ToggleKeybinds.default_state());
        assert!(!ActionName::ToggleSoundOverlap.default_state());
        assert!(!ActionName::ToggleSoundLooping.default_state());

        assert_eq!(
            serde_json::to_value(WindowState::Restored).unwrap(),
            "restored"
        );
        assert_eq!(
            serde_json::to_value(UpdaterState::UpToDate).unwrap(),
            "upToDate"
        );
        assert_eq!(
            serde_json::from_value::<UpdaterState>(json!("downloading")).unwrap(),
            UpdaterState::Downloading
        );

        // A mode outside the list does not parse: that is what drops a damaged playback
        // state entry instead of turning it into another mode.
        assert!(serde_json::from_value::<GroupMode>(json!("weighted")).is_err());
    }

    #[test]
    fn a_sound_on_its_own_is_read_from_the_data_the_window_sends() {
        let sound: SoundData = serde_json::from_value(json!({
            "uuid": "kept",
            "name": "Airhorn",
            "volume": 0.5,
            "keys": [42],
            "path": "D:/Sounds/airhorn.mp3",
            "isGroup": false
        }))
        .unwrap();
        assert_eq!(sound.base.uuid, "kept");
        assert_eq!(sound.base.name, "Airhorn");
        assert_eq!(sound.base.volume, 0.5);
        assert_eq!(sound.base.keys, [42]);
        assert_eq!(sound.path, Path::new("D:/Sounds/airhorn.mp3"));

        // A sound without a uuid gets one of its own, as the sounds to be added do.
        let fresh: SoundData = serde_json::from_value(json!({ "path": "bruh.mp3" })).unwrap();
        assert!(!fresh.base.uuid.is_empty());
        assert_eq!(fresh.base.volume, 1.0);
        assert!(serde_json::from_value::<SoundData>(json!("airhorn.mp3")).is_err());
    }

    #[test]
    fn a_recording_report_ends_its_session_one_way_or_the_other() {
        let report = |completed, cancelled| KeyRecordingArgs {
            uuid: "session".to_owned(),
            combination: vec![42],
            completed,
            cancelled,
        };
        assert!(
            !report(false, false).is_end(),
            "a report while the session runs"
        );
        assert!(
            report(true, false).is_end(),
            "every key of the recording came back up"
        );
        assert!(report(false, true).is_end(), "the session was given up");

        // What the window reads.
        let given_up = serde_json::to_value(report(false, true)).unwrap();
        assert_eq!(
            given_up,
            json!({ "uuid": "session", "combination": [42], "completed": false, "cancelled": true })
        );

        // A report from before the outcomes were written down ends nothing.
        let old: KeyRecordingArgs =
            serde_json::from_value(json!({ "uuid": "session", "combination": [42] })).unwrap();
        assert!(!old.is_end());

        // The final report of a session that was given up keeps nothing.
        let given_up = KeyRecordingArgs::given_up("session");
        assert_eq!(given_up.uuid, "session");
        assert!(given_up.combination.is_empty());
        assert!(given_up.cancelled && given_up.is_end());
    }

    #[test]
    fn a_session_says_whether_the_hook_reports_its_keys() {
        let tracked = KeyRecordingSession::tracked("session");
        assert!(tracked.hook_available);
        assert_eq!(
            serde_json::to_value(&tracked).unwrap(),
            json!({ "sessionId": "session", "hookAvailable": true })
        );

        // A session no hook reports has an id of its own, a random UUID like any other.
        let untracked = KeyRecordingSession::untracked();
        assert!(!untracked.hook_available);
        let session_id = untracked.session_id.clone();
        assert!(
            Uuid::parse_str(&session_id).is_ok_and(|uuid| uuid.get_version_num() == 4),
            "the id is a random UUID, like `randomUUID()`"
        );
        assert_ne!(
            KeyRecordingSession::untracked().session_id,
            session_id,
            "no two sessions share an id"
        );
        assert_eq!(
            serde_json::to_value(&untracked).unwrap(),
            json!({ "sessionId": session_id, "hookAvailable": false })
        );
    }
}
