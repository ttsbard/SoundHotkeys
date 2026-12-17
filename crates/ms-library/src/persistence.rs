//! Shared JSON persistence primitives
//!
//! Provides a global write lock and atomic temp-file write/replace strategy
//! for all JSON config files managed by this crate.
//!
//! Ported from `app-tts-v2` (`src-tauri/src/config/persistence.rs`); the errors are
//! [`CoreError`]s here instead of `anyhow`'s.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use ms_core::ports::CoreError;

static JSON_WRITE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn config_write_lock() -> &'static Mutex<()> {
    JSON_WRITE_LOCK.get_or_init(|| Mutex::new(()))
}

fn make_temp_path(parent: &Path, path: &Path) -> Result<PathBuf, CoreError> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| CoreError::from("System clock is before UNIX_EPOCH"))?
        .as_nanos();
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let base = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    Ok(parent.join(format!(".{}.{}.{}.tmp", base, stamp, seq)))
}

/// Atomically replace the file at `path` with `bytes`.
///
/// Writes the bytes to a same-directory temporary file, flushes it, then renames
/// the temporary file over the destination in a single step. The existing
/// destination is never deleted before replacement; if the rename fails, the
/// temporary file is removed and the destination is left untouched.
pub fn replace_file_atomically(path: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    let parent = path
        .parent()
        .ok_or_else(|| CoreError::from("Path must have a parent directory"))?;
    let tmp_path = make_temp_path(parent, path)?;

    let write_result = (|| -> Result<(), CoreError> {
        {
            let mut file = fs::File::create(&tmp_path).map_err(|error| {
                with_context(error, format!("Failed to create temp file at {tmp_path:?}"))
            })?;
            file.write_all(bytes).map_err(|error| {
                with_context(error, format!("Failed to write temp file at {tmp_path:?}"))
            })?;
            file.sync_all().map_err(|error| {
                with_context(error, format!("Failed to flush temp file at {tmp_path:?}"))
            })?;
        }

        replace_temp_file(&tmp_path, path).map_err(|error| {
            with_context(
                error,
                format!("Failed to replace file {path:?} with temp file {tmp_path:?}"),
            )
        })?;
        Ok(())
    })();

    if write_result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }

    write_result
}

#[cfg(windows)]
fn replace_temp_file(tmp_path: &Path, path: &Path) -> std::io::Result<()> {
    if !path.exists() {
        return fs::rename(tmp_path, path);
    }

    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{ReplaceFileW, REPLACE_FILE_FLAGS};

    // The paths reach the API as they are spelled, a name with an unpaired surrogate included.
    let target = wide(path);
    let replacement = wide(tmp_path);
    unsafe {
        ReplaceFileW(
            PCWSTR::from_raw(target.as_ptr()),
            PCWSTR::from_raw(replacement.as_ptr()),
            PCWSTR::null(),
            REPLACE_FILE_FLAGS(0),
            None,
            None,
        )
    }
    .map_err(|error| std::io::Error::other(error.to_string()))
}

/// The path as a null-terminated UTF-16 string, the form the Win32 API takes.
#[cfg(windows)]
fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

#[cfg(not(windows))]
fn replace_temp_file(tmp_path: &Path, path: &Path) -> std::io::Result<()> {
    fs::rename(tmp_path, path)
}

/// Write JSON content atomically to a file via [`replace_file_atomically`].
///
/// The caller is responsible for holding `config_write_lock()` to prevent
/// concurrent writers of the same logical config.
pub fn write_json_atomically(path: &Path, content: &str) -> Result<(), CoreError> {
    replace_file_atomically(path, content.as_bytes())
}

/// An I/O error with what was being done added to its message; the kind is kept.
fn with_context(error: std::io::Error, context: impl std::fmt::Display) -> CoreError {
    CoreError::Io(std::io::Error::new(
        error.kind(),
        format!("{context}: {error}"),
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, PoisonError};

    use super::*;

    fn tmp_files(dir: &Path) -> Vec<PathBuf> {
        fs::read_dir(dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.ends_with(".tmp"))
            })
            .map(|entry| entry.path())
            .collect()
    }

    // ---- write_json_atomically ----

    #[test]
    fn write_atomic_creates_new_file_with_exact_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let content = r#"{"name":"test","count":42}"#;

        write_json_atomically(&path, content).unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), content);
    }

    #[test]
    fn write_atomic_replaces_existing_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(&path, "old data").unwrap();

        let new_content = r#"{"name":"replaced","count":99}"#;
        write_json_atomically(&path, new_content).unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), new_content);
    }

    #[test]
    fn write_atomic_leaves_no_tmp_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");

        write_json_atomically(&path, "test content").unwrap();

        assert!(
            tmp_files(dir.path()).is_empty(),
            "expected no .tmp files after atomic write, found {:?}",
            tmp_files(dir.path())
        );
    }

    #[test]
    fn write_atomic_errors_when_parent_missing() {
        let dir = tempfile::tempdir().unwrap();
        let missing_parent = dir.path().join("does-not-exist").join("config.json");

        let result = write_json_atomically(&missing_parent, "content");

        assert!(result.is_err());
        let err_msg = format!("{}", result.unwrap_err());
        assert!(
            err_msg.contains("Failed to create temp file"),
            "expected error about temp file creation, got: {}",
            err_msg
        );
    }

    // ---- replace_file_atomically ----

    #[test]
    fn replace_writes_supplied_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("raw.bin");

        replace_file_atomically(&path, b"payload bytes").unwrap();

        assert_eq!(fs::read(&path).unwrap(), b"payload bytes");
    }

    #[test]
    fn replace_existing_file_preserves_new_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("raw.bin");
        fs::write(&path, b"old bytes").unwrap();

        replace_file_atomically(&path, b"new bytes").unwrap();

        assert_eq!(fs::read(&path).unwrap(), b"new bytes");
    }

    #[test]
    fn replace_failure_leaves_existing_target_unchanged_and_no_tmp_file() {
        let dir = tempfile::tempdir().unwrap();
        // A directory cannot be replaced by a file, so the rename must fail while
        // the destination (and everything else in `dir`) stays intact.
        let target = dir.path().join("target");
        fs::create_dir_all(&target).unwrap();

        let result = replace_file_atomically(&target, b"new bytes");

        assert!(result.is_err(), "replacement over a directory must fail");
        assert!(target.is_dir(), "target directory must remain unchanged");

        assert!(
            tmp_files(dir.path()).is_empty(),
            "expected no .tmp files after failed replacement, found {:?}",
            tmp_files(dir.path())
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_target_held_by_another_program_stays_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = r#"{ "minToTray": true }"#;
        fs::write(&path, original).unwrap();

        let lock = crate::test_support::hold_without_delete(&path);
        let result = replace_file_atomically(&path, b"{ \"minToTray\": false }");
        assert!(result.is_err(), "replacement under a lock must fail");

        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        assert!(
            tmp_files(dir.path()).is_empty(),
            "expected no .tmp files after failed replacement, found {:?}",
            tmp_files(dir.path())
        );

        drop(lock);
        replace_file_atomically(&path, b"{ \"minToTray\": false }").unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "{ \"minToTray\": false }"
        );
    }

    // ---- concurrency ----

    #[test]
    fn writers_holding_the_lock_never_leave_a_partially_written_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shared.json");

        // Every writer saves a payload of its own, large enough for a partial write to show.
        const WRITERS: usize = 4;
        const SAVES: usize = 25;
        let payloads: Vec<String> = (0..WRITERS)
            .map(|writer| {
                format!(
                    r#"{{"writer":{writer},"padding":"{}"}}"#,
                    "x".repeat(64 * 1024)
                )
            })
            .collect();
        let path = &path;
        let payloads = &payloads;

        let readers_stop = Arc::new(AtomicBool::new(false));
        let reader = {
            let path = path.clone();
            let seen: Vec<String> = payloads.clone();
            let stop = Arc::clone(&readers_stop);
            std::thread::spawn(move || {
                // A read may land between two saves and fail to open the file: only content
                // that is neither whole nor absent is a defect.
                while !stop.load(Ordering::Relaxed) {
                    if let Ok(content) = fs::read_to_string(&path) {
                        assert!(
                            seen.contains(&content),
                            "a reader saw a partial write: {} bytes",
                            content.len()
                        );
                    }
                }
            })
        };

        std::thread::scope(|scope| {
            for payload in payloads {
                scope.spawn(move || {
                    for _ in 0..SAVES {
                        let _guard = config_write_lock()
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        write_json_atomically(path, payload).unwrap();
                    }
                });
            }
        });

        readers_stop.store(true, Ordering::Relaxed);
        reader.join().unwrap();

        let final_content = fs::read_to_string(path).unwrap();
        assert!(payloads.contains(&final_content));
        assert!(tmp_files(dir.path()).is_empty());
    }
}
