//! The saved geometry of the main window (`windowState.json`).
//!
//! The geometry is kept apart from the settings: a moved or resized window changes it many
//! times, while the settings are written only when something of them changes. The file holds
//! the outer position in physical pixels and the inner size in logical pixels, with whether the
//! window was maximized. The position is physical because a logical position is not unique on a
//! desktop of screens with different scales; the size is logical because a window keeps its
//! logical size on a screen of another scale.
//!
//! A profile of a version before this file kept the three values in `settings.json` as
//! `windowSize`, `windowPosition` and `windowIsMaximized`. They are read once, when the file
//! does not exist yet, moved into this file, and removed from the settings. The old position is
//! logical and is resolved against the screens that are there.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::PoisonError;

use ms_core::ports::CoreError;
use ms_library::persistence::{config_write_lock, write_json_atomically};
use ms_library::storage::{to_json, Storage};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The file that holds the geometry, in the profile folder next to `settings.json`.
pub const WINDOW_STATE_FILE: &str = "windowState.json";

/// The settings of a version before this file, in the order the old file had them.
const LEGACY_KEYS: [&str; 3] = ["windowSize", "windowPosition", "windowIsMaximized"];

/// A screen as the window sees it: where it is in physical pixels, how big it is in physical
/// pixels, and the factor its logical pixels are multiplied by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonitorGeometry {
    pub position: [i32; 2],
    pub size: [u32; 2],
    pub scale_factor: f64,
}

impl MonitorGeometry {
    fn scale(&self) -> f64 {
        usable_scale(self.scale_factor)
    }

    /// Whether a physical point is on this screen: the left and top edges are on it, the right
    /// and bottom edges are not, so that a point between two screens belongs to one of them.
    fn contains(&self, point: [f64; 2]) -> bool {
        let (x, y) = (f64::from(self.position[0]), f64::from(self.position[1]));
        point[0] >= x
            && point[0] < x + f64::from(self.size[0])
            && point[1] >= y
            && point[1] < y + f64::from(self.size[1])
    }
}

/// What `windowState.json` holds.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowStateData {
    /// The outer position of the window: `[x, y]` in physical pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f64; 2]>,
    /// The inner size of the window: `[width, height]` in logical pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[f64; 2]>,
    /// Whether the window was maximized. The position and size are then the normal ones it
    /// comes back to when it is restored.
    #[serde(default)]
    pub maximized: bool,
}

/// What the window says of itself when it is asked to remember where it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowObservation {
    pub minimized: bool,
    pub maximized: bool,
    pub scale_factor: Option<f64>,
    /// The inner size in physical pixels, as the window reports it.
    pub inner_size: Option<[u32; 2]>,
    /// The outer position in physical pixels, as the window reports it.
    pub outer_position: Option<[i32; 2]>,
}

/// Where the window is to be made: the values for the builder and the exact physical geometry
/// for after it is built.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub maximized: bool,
    pub scale_factor: f64,
    pub position_logical: Option<[f64; 2]>,
    pub position_physical: Option<[i32; 2]>,
    pub size_logical: Option<[f64; 2]>,
    pub size_physical: Option<[u32; 2]>,
}

/// Records the window as it is now. A minimized or maximized window keeps the normal position
/// and size it had before it was either: those are what it comes back to. A minimized window
/// keeps the maximized flag too, so that minimizing a maximized window to the tray does not
/// make it come back restored.
pub fn remember(state: &mut WindowStateData, observed: WindowObservation) {
    if observed.minimized {
        return;
    }
    state.maximized = observed.maximized;
    if observed.maximized {
        return;
    }
    if let (Some([width, height]), Some(scale)) = (observed.inner_size, observed.scale_factor) {
        let scale = usable_scale(scale);
        if width > 0 && height > 0 {
            let size = [f64::from(width) / scale, f64::from(height) / scale];
            if size.iter().all(|value| value.is_finite()) {
                state.size = Some(size);
            }
        }
    }
    if let Some([x, y]) = observed.outer_position {
        state.position = Some([f64::from(x), f64::from(y)]);
    }
}

/// What the window is made with, from what was saved and from the screens that are there now.
/// A position on a screen that is gone is not restored: the window is centered on the primary
/// screen instead. A size too large for its screen is limited to that screen, and a position
/// whose window would hang over an edge is pulled back so that its title bar stays reachable.
/// A size is kept in logical pixels, so the window has the same logical size on a screen of
/// another scale.
pub fn placement(state: &WindowStateData, monitors: &[MonitorGeometry]) -> Placement {
    let target_monitor = state.position.filter(finite).and_then(|point| {
        monitors
            .iter()
            .find(|monitor| monitor.contains(point))
            .copied()
    });
    let active_monitor = target_monitor.or_else(|| monitors.first().copied());
    let target_scale = active_monitor.map_or(1.0, |monitor| monitor.scale());
    let mut size_logical = state
        .size
        .filter(|size| finite(size) && size[0] > 0.0 && size[1] > 0.0);
    if let (Some(size), Some(monitor)) = (size_logical.as_mut(), active_monitor) {
        let scale = monitor.scale();
        let max_width = f64::from(monitor.size[0]) / scale;
        let max_height = f64::from(monitor.size[1]) / scale;
        size[0] = size[0].min(max_width);
        size[1] = size[1].min(max_height);
    }
    let size_physical = size_logical.and_then(|size| {
        let width = (size[0] * target_scale).round();
        let height = (size[1] * target_scale).round();
        if !width.is_finite()
            || !height.is_finite()
            || width < 1.0
            || height < 1.0
            || width > f64::from(u32::MAX)
            || height > f64::from(u32::MAX)
        {
            return None;
        }
        Some([width as u32, height as u32])
    });
    let (position_logical, position_physical) =
        match (target_monitor, state.position.filter(finite)) {
            (Some(monitor), Some(position)) => {
                let position = clamp_to_monitor(position, size_physical, &monitor);
                let scale = monitor.scale();
                (
                    Some([position[0] / scale, position[1] / scale]),
                    physical_position(position),
                )
            }
            _ => (None, None),
        };
    Placement {
        maximized: state.maximized,
        scale_factor: target_scale,
        position_logical,
        position_physical,
        size_logical,
        size_physical,
    }
}

/// Reads the saved geometry, migrating the old settings fields the first time the file is not
/// there. Nothing is written while the profile is [`backup_blocked`]: the old fields are then
/// read into memory only, and the migration is done again on the next start.
///
/// [`backup_blocked`]: crate::state::App::backup_blocked
pub fn load(
    storage: &Storage,
    monitors: &[MonitorGeometry],
    backup_blocked: bool,
) -> WindowStateData {
    let path = window_state_path(storage);
    if let Some(state) = read_window_state(&path) {
        // The old fields may be left from a start between the two writes of the migration. The
        // file is what counts; the fields are only taken out of the settings, never read again.
        if !backup_blocked {
            if let Err(error) = strip_legacy_settings(storage) {
                log::warn!(
                    "The old window geometry could not be removed from settings.json: {error}"
                );
            }
        }
        return state;
    }
    let Some(legacy) = legacy_geometry(storage) else {
        return WindowStateData::default();
    };
    let state = legacy.into_state(monitors);
    if backup_blocked {
        log::warn!("windowState.json is not written: profile saving is disabled");
        return state;
    }
    if let Err(error) = save(storage, &state) {
        // The old fields stay where they are: they are the only copy of the geometry then.
        log::error!(
            "windowState.json could not be written while moving the old window geometry: {error}"
        );
        return state;
    }
    if let Err(error) = strip_legacy_settings(storage) {
        log::warn!("The old window geometry could not be removed from settings.json: {error}");
    }
    state
}

/// Saves the geometry atomically, in the profile folder. The folder is made when it does not
/// exist yet. Nothing is written while the profile is [`backup_blocked`]; the caller checks
/// that before asking.
pub fn save(storage: &Storage, state: &WindowStateData) -> Result<(), CoreError> {
    let path = window_state_path(storage);
    let json = to_json(state)?;
    let _guard = config_write_lock()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    write_json_atomically(&path, &json)
}

/// Where the geometry of the profile `storage` is kept.
pub fn window_state_path(storage: &Storage) -> PathBuf {
    storage.dir().join(WINDOW_STATE_FILE)
}

/// A pair of finite numbers. A non-number in the array is left out, as the old settings read
/// their numbers; only a pair that is left is geometry.
fn numbers(value: Option<&Value>) -> Option<[f64; 2]> {
    let values: Vec<f64> = value?
        .as_array()?
        .iter()
        .filter_map(Value::as_f64)
        .filter(|value| value.is_finite())
        .collect();
    match values.as_slice() {
        [x, y] => Some([*x, *y]),
        _ => None,
    }
}

fn finite(point: &[f64; 2]) -> bool {
    point.iter().all(|value| value.is_finite())
}

fn usable_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

fn physical_position([x, y]: [f64; 2]) -> Option<[i32; 2]> {
    let (x, y) = (x.round(), y.round());
    let fits = |value: f64| {
        value.is_finite() && value >= f64::from(i32::MIN) && value <= f64::from(i32::MAX)
    };
    (fits(x) && fits(y)).then_some([x as i32, y as i32])
}

/// Pulls a position back to a screen so that the window, with its known physical size, does not
/// hang over the right or bottom edge. A size as large as the screen puts the window at its
/// origin. Without a known size the point itself is kept on the screen.
fn clamp_to_monitor(
    position: [f64; 2],
    size: Option<[u32; 2]>,
    monitor: &MonitorGeometry,
) -> [f64; 2] {
    let left = f64::from(monitor.position[0]);
    let top = f64::from(monitor.position[1]);
    let right = left + f64::from(monitor.size[0]);
    let bottom = top + f64::from(monitor.size[1]);
    let (width, height) = match size {
        Some([width, height]) => (f64::from(width), f64::from(height)),
        None => (0.0, 0.0),
    };
    let max_x = (right - width).max(left);
    let max_y = (bottom - height).max(top);
    [
        position[0].clamp(left, max_x),
        position[1].clamp(top, max_y),
    ]
}

fn read_window_state(path: &Path) -> Option<WindowStateData> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return None,
        Err(error) => {
            log::warn!("{} could not be read: {error}", path.display());
            return None;
        }
    };
    let value: Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(error) => {
            log::warn!("{} is not valid JSON: {error}", path.display());
            return None;
        }
    };
    let Some(object) = value.as_object() else {
        log::warn!("{} is not a JSON object", path.display());
        return None;
    };
    Some(WindowStateData {
        position: object
            .get("position")
            .and_then(|value| numbers(Some(value))),
        size: object
            .get("size")
            .and_then(|value| numbers(Some(value)))
            .filter(|size| size[0] > 0.0 && size[1] > 0.0),
        maximized: object
            .get("maximized")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

/// The geometry a version before `windowState.json` kept in `settings.json`.
struct LegacyGeometry {
    logical_position: Option<[f64; 2]>,
    size: Option<[f64; 2]>,
    maximized: bool,
}

impl LegacyGeometry {
    fn into_state(self, monitors: &[MonitorGeometry]) -> WindowStateData {
        WindowStateData {
            position: self
                .logical_position
                .map(|position| logical_position_to_physical(position, monitors)),
            size: self.size,
            maximized: self.maximized,
        }
    }
}

fn legacy_geometry(storage: &Storage) -> Option<LegacyGeometry> {
    let text = fs::read_to_string(storage.settings_path()).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let object = value.as_object()?;
    if !LEGACY_KEYS.iter().any(|key| object.contains_key(*key)) {
        return None;
    }
    Some(LegacyGeometry {
        logical_position: numbers(object.get("windowPosition")),
        size: numbers(object.get("windowSize")).filter(|size| size[0] > 0.0 && size[1] > 0.0),
        maximized: object
            .get("windowIsMaximized")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

/// Takes the old geometry fields out of `settings.json`, atomically, and leaves every other
/// field as it is. Nothing is written when the file has none of them.
fn strip_legacy_settings(storage: &Storage) -> Result<(), CoreError> {
    let path = storage.settings_path();
    let _guard = config_write_lock()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let mut value: Value = serde_json::from_str(&text)?;
    let Some(object) = value.as_object_mut() else {
        return Ok(());
    };
    let mut changed = false;
    for key in LEGACY_KEYS {
        changed |= object.remove(key).is_some();
    }
    if !changed {
        return Ok(());
    }
    write_json_atomically(&path, &to_json(&value)?)
}

/// Old positions used the same monitor scale on both axes. If multiple screens
/// fit, prefer the point closest to its screen origin. An unmatched position
/// falls back to the primary scale and placement will center it if necessary.
fn logical_position_to_physical(position: [f64; 2], monitors: &[MonitorGeometry]) -> [f64; 2] {
    let scaled = |scale: f64| [position[0] * scale, position[1] * scale];
    monitors
        .iter()
        .filter_map(|monitor| {
            let point = scaled(monitor.scale());
            if !monitor.contains(point) {
                return None;
            }
            let dx = point[0] - f64::from(monitor.position[0]);
            let dy = point[1] - f64::from(monitor.position[1]);
            Some((dx.hypot(dy), point))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, point)| point)
        .unwrap_or_else(|| scaled(monitors.first().map_or(1.0, MonitorGeometry::scale)))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::json;
    use tempfile::TempDir;

    use super::*;

    fn monitors() -> Vec<MonitorGeometry> {
        vec![
            MonitorGeometry {
                position: [0, 0],
                size: [1920, 1080],
                scale_factor: 1.0,
            },
            MonitorGeometry {
                position: [1920, 0],
                size: [2560, 1440],
                scale_factor: 1.5,
            },
        ]
    }

    fn profile() -> (TempDir, Storage) {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(dir.path());
        (dir, storage)
    }

    fn state_with_geometry() -> WindowStateData {
        WindowStateData {
            position: Some([1920.0, 240.0]),
            size: Some([800.0, 600.0]),
            maximized: false,
        }
    }

    #[test]
    fn a_normal_window_keeps_its_physical_position_and_logical_size() {
        let mut state = WindowStateData::default();
        remember(
            &mut state,
            WindowObservation {
                minimized: false,
                maximized: false,
                scale_factor: Some(1.5),
                inner_size: Some([1200, 900]),
                outer_position: Some([-1920, 120]),
            },
        );
        assert_eq!(state.position, Some([-1920.0, 120.0]));
        assert_eq!(state.size, Some([800.0, 600.0]));
        assert!(!state.maximized);
    }

    #[test]
    fn a_minimized_window_does_not_overwrite_its_normal_geometry() {
        let mut state = state_with_geometry();
        let before = state.clone();
        remember(
            &mut state,
            WindowObservation {
                minimized: true,
                maximized: false,
                scale_factor: Some(1.0),
                inner_size: Some([160, 28]),
                outer_position: Some([-32000, -32000]),
            },
        );
        assert_eq!(state, before);
    }

    #[test]
    fn a_maximized_window_keeps_the_normal_size_place_and_monitor() {
        let mut state = state_with_geometry();
        remember(
            &mut state,
            WindowObservation {
                minimized: false,
                maximized: true,
                scale_factor: Some(1.5),
                inner_size: Some([2560, 1440]),
                outer_position: Some([1920, 0]),
            },
        );
        assert!(state.maximized);
        assert_eq!(state.position, Some([1920.0, 240.0]));
        assert_eq!(state.size, Some([800.0, 600.0]));
    }

    #[test]
    fn a_position_on_a_scaled_monitor_is_restored_for_the_window_builder() {
        let state = WindowStateData {
            position: Some([2880.0, 300.0]),
            size: Some([800.0, 600.0]),
            maximized: false,
        };
        let placement = placement(&state, &monitors());
        // The second screen starts at physical x=1920 and is at 150%.
        assert_eq!(placement.position_physical, Some([2880, 300]));
        assert_eq!(placement.position_logical, Some([1920.0, 200.0]));
        assert_eq!(placement.scale_factor, 1.5);
        assert_eq!(placement.size_logical, Some([800.0, 600.0]));
        assert_eq!(placement.size_physical, Some([1200, 900]));
        assert!(!placement.maximized);
    }

    #[test]
    fn the_same_logical_size_gets_the_physical_size_of_the_other_screen() {
        let state = WindowStateData {
            position: Some([120.0, 80.0]),
            size: Some([800.0, 600.0]),
            maximized: false,
        };
        assert_eq!(
            placement(&state, &monitors()).size_physical,
            Some([800, 600])
        );
        let moved = WindowStateData {
            position: Some([2880.0, 600.0]),
            ..state
        };
        assert_eq!(
            placement(&moved, &monitors()).size_physical,
            Some([1200, 900])
        );
    }

    #[test]
    fn a_position_on_a_monitor_that_is_gone_centers_the_window() {
        let state = WindowStateData {
            position: Some([9000.0, 600.0]),
            size: Some([800.0, 600.0]),
            maximized: false,
        };
        let placement = placement(&state, &monitors());
        assert_eq!(placement.position_logical, None);
        assert_eq!(placement.position_physical, None);
        // The size is still kept, and it is the primary screen's scale that it is made with.
        assert_eq!(placement.size_logical, Some([800.0, 600.0]));
        assert_eq!(placement.size_physical, Some([800, 600]));
        assert_eq!(placement.scale_factor, 1.0);
    }

    #[test]
    fn the_right_and_bottom_edges_of_a_screen_are_not_on_it() {
        let monitor = MonitorGeometry {
            position: [0, 0],
            size: [1920, 1080],
            scale_factor: 1.0,
        };
        assert!(monitor.contains([0.0, 0.0]));
        assert!(!monitor.contains([1920.0, 10.0]));
        assert!(!monitor.contains([10.0, 1080.0]));
        // A point on the next screen's left edge belongs to that screen.
        let state = WindowStateData {
            position: Some([1920.0, 0.0]),
            size: Some([800.0, 600.0]),
            maximized: false,
        };
        assert_eq!(placement(&state, &[monitor]).position_physical, None);
        assert_eq!(
            placement(&state, &monitors()).position_physical,
            Some([1920, 0])
        );
    }

    #[test]
    fn a_size_too_large_for_the_screen_is_limited_to_it() {
        let state = WindowStateData {
            position: Some([100.0, 100.0]),
            size: Some([5000.0, 4000.0]),
            maximized: false,
        };
        let placement = placement(&state, &monitors());
        assert_eq!(placement.size_logical, Some([1920.0, 1080.0]));
        assert_eq!(placement.size_physical, Some([1920, 1080]));
        // The window fills the screen, so its origin is the screen's origin.
        assert_eq!(placement.position_physical, Some([0, 0]));
        assert_eq!(placement.position_logical, Some([0.0, 0.0]));
    }

    #[test]
    fn a_window_that_would_hang_over_an_edge_is_pulled_back_to_its_title_bar() {
        let state = WindowStateData {
            position: Some([1900.0, 100.0]),
            size: Some([800.0, 600.0]),
            maximized: false,
        };
        let placement = placement(&state, &monitors());
        // 1920 - 800: the whole window is back on the primary screen.
        assert_eq!(placement.position_physical, Some([1120, 100]));
        assert_eq!(placement.position_logical, Some([1120.0, 100.0]));
        assert_eq!(placement.size_logical, Some([800.0, 600.0]));
    }

    #[test]
    fn a_maximized_window_is_still_placed_on_its_own_monitor() {
        let state = WindowStateData {
            position: Some([2880.0, 300.0]),
            size: Some([800.0, 600.0]),
            maximized: true,
        };
        let placement = placement(&state, &monitors());
        assert!(placement.maximized);
        assert_eq!(placement.position_physical, Some([2880, 300]));
        assert_eq!(placement.position_logical, Some([1920.0, 200.0]));
    }

    #[test]
    fn the_legacy_logical_position_is_resolved_against_the_screen_it_belongs_to() {
        // Logical 1400 on the primary screen is physical 1400; on the second screen at 150%
        // it is physical 2100, nearer that screen's origin, as the window toolkit resolves it.
        assert_eq!(
            logical_position_to_physical([1400.0, 100.0], &monitors()),
            [2100.0, 150.0]
        );
        // A point that is only on the primary screen stays there.
        assert_eq!(
            logical_position_to_physical([100.0, 100.0], &monitors()),
            [100.0, 100.0]
        );
    }

    #[test]
    fn the_old_settings_geometry_is_read_once_and_removed_from_the_settings() {
        let (_dir, storage) = profile();
        fs::create_dir_all(storage.dir()).unwrap();
        fs::write(
            storage.settings_path(),
            serde_json::to_string_pretty(&json!({
                "mainDevice": "default",
                "closeAction": "tray",
                "windowSize": [1200, 800],
                "windowPosition": [120, 80],
                "windowIsMaximized": true
            }))
            .unwrap(),
        )
        .unwrap();

        let state = load(&storage, &monitors(), false);
        assert_eq!(state.size, Some([1200.0, 800.0]));
        assert_eq!(state.position, Some([120.0, 80.0]));
        assert!(state.maximized);

        let saved: Value =
            serde_json::from_str(&fs::read_to_string(window_state_path(&storage)).unwrap())
                .unwrap();
        assert_eq!(saved["size"], json!([1200.0, 800.0]));
        assert_eq!(saved["position"], json!([120.0, 80.0]));
        assert_eq!(saved["maximized"], json!(true));

        let settings: Value =
            serde_json::from_str(&fs::read_to_string(storage.settings_path()).unwrap()).unwrap();
        for key in LEGACY_KEYS {
            assert!(
                settings.get(key).is_none(),
                "{key} was left in settings.json"
            );
        }
        assert_eq!(settings["mainDevice"], json!("default"));
        assert_eq!(settings["closeAction"], json!("tray"));

        // A later start reads the new file alone, even if an old settings file still had the
        // fields: the file is the one that now owns the geometry.
        fs::write(
            storage.settings_path(),
            serde_json::to_string_pretty(&json!({
                "mainDevice": "other",
                "windowSize": [1024, 768],
                "windowPosition": [30, 40],
                "windowIsMaximized": false
            }))
            .unwrap(),
        )
        .unwrap();
        let again = load(&storage, &monitors(), false);
        assert_eq!(again, state);
        let settings: Value =
            serde_json::from_str(&fs::read_to_string(storage.settings_path()).unwrap()).unwrap();
        for key in LEGACY_KEYS {
            assert!(
                settings.get(key).is_none(),
                "{key} was left in settings.json"
            );
        }
        assert_eq!(settings["mainDevice"], json!("other"));
    }

    #[test]
    fn the_geometry_is_saved_atomically_and_read_back() {
        let (_dir, storage) = profile();
        let state = state_with_geometry();
        save(&storage, &state).unwrap();

        let text = fs::read_to_string(window_state_path(&storage)).unwrap();
        assert!(text.starts_with("{\n    \"position\": ["), "{text}");
        assert!(text.contains("\"maximized\": false"), "{text}");
        assert_eq!(load(&storage, &monitors(), false), state);

        let leftovers: Vec<String> = fs::read_dir(storage.dir())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.ends_with(".tmp"))
            })
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(leftovers.is_empty(), "temporary files left: {leftovers:?}");
    }

    #[test]
    fn a_failed_save_leaves_no_temporary_file_behind() {
        let (_dir, storage) = profile();
        let target = window_state_path(&storage);
        fs::create_dir_all(&target).unwrap();
        assert!(save(&storage, &state_with_geometry()).is_err());
        assert!(target.is_dir());
        let leftovers = fs::read_dir(storage.dir())
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.ends_with(".tmp"))
            })
            .count();
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn nothing_is_written_while_the_profile_is_backup_blocked() {
        let (_dir, storage) = profile();
        fs::create_dir_all(storage.dir()).unwrap();
        let settings = json!({
            "mainDevice": "default",
            "windowSize": [1200, 800],
            "windowPosition": [120, 80]
        });
        fs::write(
            storage.settings_path(),
            serde_json::to_string_pretty(&settings).unwrap(),
        )
        .unwrap();
        let state = load(&storage, &monitors(), true);
        assert_eq!(state.size, Some([1200.0, 800.0]));
        assert!(!window_state_path(&storage).exists());
        let after: Value =
            serde_json::from_str(&fs::read_to_string(storage.settings_path()).unwrap()).unwrap();
        assert_eq!(after, settings);
    }
}
