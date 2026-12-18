//! The persisted outcome of the update checks:
//! `<app data>/SoundHotkeys/updates/state.json`.
//!
//! The schedule switches live in `Settings.json` (see
//! `ms_core::models::UpdateSettings`); everything a restart must restore about
//! the completed checks — the found release, the success time, the record of
//! the last attempt, the hidden version, the confirmed availability of the
//! installer — lives here instead, so a check attempt never rewrites
//! `Settings.json`. There is no migration: the file of a profile that never
//! checked is simply not there.
//!
//! Durability rules: writes reuse the atomic JSON replace of
//! `ms_library::persistence` under one in-process lock, so concurrent
//! read-modify-write transactions serialize and the file is never observed
//! half-written. Reads are tolerant: a missing file is a normal empty state,
//! and a broken or unavailable file logs a warning and yields the empty state
//! instead of failing; the next successful write replaces the damaged file.
//!
//! Unlike `app-tts-v2`, the directory is fixed for the whole process — the
//! application has one profile and no data-root switch — so the store carries
//! it from birth and no attempt record has to be pinned to it.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ms_core::models::UpdateRelease;
use ms_library::persistence::{config_write_lock, write_json_atomically};
use serde::{Deserialize, Serialize};

/// File name inside the state directory.
const STATE_FILE_NAME: &str = "state.json";
/// Subdirectory of the profile holding the state file.
const STATE_DIR_NAME: &str = "updates";

/// Serializes all readers and read-modify-write transactions of the state
/// file within this process — the same lock every profile JSON file is read
/// and written under, so the atomic replace never interleaves with a read.
fn state_write_lock() -> &'static Mutex<()> {
    config_write_lock()
}

/// The persisted outcome of the update checks: the fields a restart must
/// restore, stored in [`STATE_FILE_NAME`] (see the module docs). Every field
/// is optional and defaults to `None`, so a partial or older file loads as
/// "unknown" rather than failing; unknown extra keys are ignored for forward
/// compatibility.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStateRecord {
    /// The last stable release a check found; `None` — no successful check
    /// has completed. The window rebuilds its card from it after a restart.
    #[serde(default)]
    pub last_release: Option<UpdateRelease>,
    /// RFC3339 (UTC) of the last successful check, manual ones included.
    /// Unchanged by a failed attempt.
    #[serde(default)]
    pub last_check_at: Option<String>,
    /// RFC3339 (UTC) of the last completed attempt (success or failure,
    /// manual included); the periodic schedule counts from it.
    #[serde(default)]
    pub last_attempt_at: Option<String>,
    /// Stable code of the last failed attempt; `None` — the last attempt
    /// succeeded or no attempt has completed yet.
    #[serde(default)]
    pub last_attempt_error: Option<String>,
    /// The version whose update panel the user closed; a newer release shows
    /// the panel again.
    #[serde(default)]
    pub dismissed_version: Option<String>,
    /// The confirmed availability of the signed installer for
    /// `last_release`, recorded by the artifact probe: `Some(true)` — a probe
    /// found the matching NSIS installer and signature for exactly this
    /// release version, `Some(false)` — a probe proved them missing, `None` —
    /// never confirmed. The flag restores the «Обновить» button right after a
    /// restart, without waiting for a fresh network probe. It is never
    /// attached to a release other than the stored `last_release`, and a
    /// check that finds a different release resets it.
    #[serde(default)]
    pub install_available: Option<bool>,
}

/// Persistence owner of [`UpdateStateRecord`]. The directory is the
/// `updates` subdirectory of the profile; an explicit one replaces it for
/// isolated test paths.
pub struct UpdateStateStore {
    state_dir: PathBuf,
}

impl UpdateStateStore {
    /// The store of the profile: `<profile>/updates`.
    pub fn new(profile_dir: impl AsRef<Path>) -> Self {
        Self {
            state_dir: profile_dir.as_ref().join(STATE_DIR_NAME),
        }
    }

    /// Path of the state file.
    fn state_path(&self) -> PathBuf {
        self.state_dir.join(STATE_FILE_NAME)
    }

    /// Tolerant read of one file: missing — the normal empty state; broken or
    /// unreadable — a warning and the empty state, never an error, so a
    /// damaged file cannot break startup.
    fn read_file(path: &Path) -> UpdateStateRecord {
        if !path.exists() {
            return UpdateStateRecord::default();
        }
        let content = match fs::read_to_string(path) {
            Ok(content) => content,
            Err(error) => {
                log::warn!(
                    "The update state file {} could not be read; treating as empty: {error}",
                    path.display()
                );
                return UpdateStateRecord::default();
            }
        };
        match serde_json::from_str(&content) {
            Ok(record) => record,
            Err(error) => {
                log::warn!(
                    "The update state file {} is broken; treating as empty: {error}",
                    path.display()
                );
                UpdateStateRecord::default()
            }
        }
    }

    /// Read the persisted state. Never fails: see [`Self::read_file`].
    pub fn load(&self) -> UpdateStateRecord {
        let _guard = state_write_lock().lock().expect("update state write lock");
        Self::read_file(&self.state_path())
    }

    /// One serialized read-modify-write transaction: read the current record
    /// (tolerantly), apply the mutation, replace the file atomically. The
    /// shared lock serializes concurrent transactions, so interleaved writers
    /// cannot lose one another's fields. A write failure returns `Err` and
    /// leaves the previous file untouched; a damaged file read as empty is
    /// replaced by this write.
    pub fn update(&self, mutate: impl FnOnce(&mut UpdateStateRecord)) -> Result<(), String> {
        let _guard = state_write_lock().lock().expect("update state write lock");
        let path = self.state_path();
        let mut record = Self::read_file(&path);
        mutate(&mut record);
        let content = serde_json::to_string_pretty(&record)
            .map_err(|error| format!("the update state could not be serialized: {error}"))?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                format!("the update state directory could not be made: {error}")
            })?;
        }
        write_json_atomically(&path, &content)
            .map_err(|error| format!("the update state file could not be written: {error}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_state_dir(tag: &str) -> PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "soundhotkeys-update-state-{tag}-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_release(version: &str) -> UpdateRelease {
        UpdateRelease {
            version: version.to_string(),
            name: Some(format!("SoundHotkeys {version}")),
            notes: "What is new".to_string(),
            url: format!("https://github.com/ttsbard/SoundHotkeys/releases/tag/v{version}"),
            published_at: Some("2026-11-16T08:00:00Z".to_string()),
        }
    }

    /// A missing file is the normal empty state: `load` returns defaults,
    /// never fails and never creates anything on disk.
    #[test]
    fn missing_state_file_loads_empty_without_side_effects() {
        let dir = temp_state_dir("missing");
        let store = UpdateStateStore::new(&dir);

        assert_eq!(store.load(), UpdateStateRecord::default());
        assert!(
            !dir.join(STATE_DIR_NAME).exists(),
            "load must not create anything"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A broken (unparsable) or unreadable file must not break anything:
    /// `load` warns and yields the empty state, and the next successful
    /// `update` replaces the damaged file.
    #[test]
    fn broken_state_file_is_safe_and_heals_on_next_write() {
        let dir = temp_state_dir("broken");
        let state_dir = dir.join(STATE_DIR_NAME);
        std::fs::create_dir_all(&state_dir).unwrap();
        std::fs::write(state_dir.join(STATE_FILE_NAME), "{ not json !!!").unwrap();
        let store = UpdateStateStore::new(&dir);

        assert_eq!(store.load(), UpdateStateRecord::default());

        // The heal: a successful transaction overwrites the garbage.
        store
            .update(|state| {
                state.last_release = Some(sample_release("1.9.0"));
                state.last_check_at = Some("2026-11-18T10:00:00Z".to_string());
            })
            .unwrap();
        let healed = store.load();
        assert_eq!(
            healed.last_release.as_ref().map(|r| r.version.as_str()),
            Some("1.9.0")
        );
        assert_eq!(
            healed.last_check_at.as_deref(),
            Some("2026-11-18T10:00:00Z")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A legacy state file written before the `installAvailable` field
    /// existed loads without it: the missing key defaults to `None` (the
    /// probe-on-read behavior), and every other field stays intact.
    #[test]
    fn legacy_state_file_without_install_flag_loads_as_none() {
        let dir = temp_state_dir("legacy-flag");
        let state_dir = dir.join(STATE_DIR_NAME);
        std::fs::create_dir_all(&state_dir).unwrap();
        // The exact shape an older version persisted: no install flag key.
        std::fs::write(
            state_dir.join(STATE_FILE_NAME),
            r#"{
  "lastRelease": {
    "version": "1.9.0",
    "name": "SoundHotkeys 1.9.0",
    "notes": "What is new",
    "url": "https://github.com/ttsbard/SoundHotkeys/releases/tag/v1.9.0",
    "publishedAt": "2026-11-16T08:00:00Z"
  },
  "lastCheckAt": "2026-11-18T09:00:00Z",
  "lastAttemptAt": "2026-11-18T09:00:00Z",
  "lastAttemptError": null,
  "dismissedVersion": null
}"#,
        )
        .unwrap();
        let store = UpdateStateStore::new(&dir);

        let record = store.load();
        assert_eq!(
            record.last_release.as_ref().map(|r| r.version.as_str()),
            Some("1.9.0"),
            "the legacy release is intact"
        );
        assert_eq!(
            record.install_available, None,
            "the missing flag reads as never confirmed"
        );

        // The next transaction preserves the untouched flag (None) alongside
        // the mutated fields.
        store
            .update(|state| state.last_attempt_at = Some("2026-11-19T10:00:00Z".to_string()))
            .unwrap();
        assert_eq!(store.load().install_available, None);

        // The flag survives a roundtrip once written, including across store
        // instances (the restart seam).
        let writer = UpdateStateStore::new(&dir);
        writer
            .update(|state| state.install_available = Some(true))
            .unwrap();
        let reloaded = UpdateStateStore::new(&dir);
        assert_eq!(reloaded.load().install_available, Some(true));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A fresh store instance (a restarted process) reads what a previous
    /// instance persisted: the saved result and the attempt time survive.
    #[test]
    fn new_store_instance_reads_saved_result_and_attempt_time() {
        let dir = temp_state_dir("restart");
        let first = UpdateStateStore::new(&dir);
        first
            .update(|state| {
                state.last_release = Some(sample_release("1.9.0"));
                state.last_check_at = Some("2026-11-18T09:00:00Z".to_string());
                state.last_attempt_at = Some("2026-11-18T12:30:00Z".to_string());
                state.last_attempt_error = Some("network".to_string());
                state.dismissed_version = Some("1.9.0".to_string());
            })
            .unwrap();

        let reloaded = UpdateStateStore::new(&dir);
        let record = reloaded.load();
        assert_eq!(
            record.last_release.as_ref().map(|r| r.version.as_str()),
            Some("1.9.0")
        );
        assert_eq!(
            record.last_check_at.as_deref(),
            Some("2026-11-18T09:00:00Z")
        );
        assert_eq!(
            record.last_attempt_at.as_deref(),
            Some("2026-11-18T12:30:00Z")
        );
        assert_eq!(record.last_attempt_error.as_deref(), Some("network"));
        assert_eq!(record.dismissed_version.as_deref(), Some("1.9.0"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A write failure surfaces as `Err` and leaves the previously stored
    /// record untouched (the state directory is a file, so no write can
    /// succeed and no state file appears).
    #[test]
    fn write_failure_surfaces_error_and_creates_nothing() {
        let dir = temp_state_dir("write-fail");
        // A file where the state directory should be breaks every write.
        std::fs::write(dir.join(STATE_DIR_NAME), b"not a directory").unwrap();
        let store = UpdateStateStore::new(&dir);

        // Reads stay safe (missing state file inside an unusable directory).
        assert_eq!(store.load(), UpdateStateRecord::default());
        assert!(
            store
                .update(|state| state.last_attempt_at = Some("x".to_string()))
                .is_err(),
            "a write into an unusable directory must fail"
        );
        assert!(!dir.join(STATE_DIR_NAME).join(STATE_FILE_NAME).exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Concurrent transactions on one shared file serialize: after parallel
    /// writers the file parses and carries one of the written values — no
    /// torn writes, no lost fields from interleaved read-modify-write.
    #[test]
    fn concurrent_updates_serialize_into_a_consistent_file() {
        let dir = temp_state_dir("concurrent");
        let store = UpdateStateStore::new(&dir);
        store
            .update(|state| {
                state.last_release = Some(sample_release("1.8.0"));
                state.dismissed_version = Some("1.8.0".to_string());
            })
            .unwrap();

        const THREADS: usize = 6;
        const ROUNDS: usize = 25;
        let mut handles = Vec::new();
        for thread in 0..THREADS {
            let store = UpdateStateStore::new(&dir);
            handles.push(std::thread::spawn(move || {
                for round in 0..ROUNDS {
                    store
                        .update(|state| {
                            state.last_attempt_at =
                                Some(format!("2026-11-18T{thread:02}:{round:02}:00Z"));
                            state.last_attempt_error = Some("network".to_string());
                        })
                        .expect("every concurrent update must succeed");
                }
            }));
        }
        for handle in handles {
            handle.join().expect("writer thread must not panic");
        }

        let record = store.load();
        assert!(
            record.last_attempt_at.is_some(),
            "the final record carries one of the written attempt times"
        );
        assert_eq!(record.last_attempt_error.as_deref(), Some("network"));
        // Fields untouched by the concurrent writers survive every write.
        assert_eq!(
            record.last_release.as_ref().map(|r| r.version.as_str()),
            Some("1.8.0")
        );
        assert_eq!(record.dismissed_version.as_deref(), Some("1.8.0"));
        // The file on disk is valid JSON matching the final in-memory read.
        let raw = std::fs::read_to_string(dir.join(STATE_DIR_NAME).join(STATE_FILE_NAME)).unwrap();
        let on_disk: UpdateStateRecord = serde_json::from_str(&raw).unwrap();
        assert_eq!(on_disk, record);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
