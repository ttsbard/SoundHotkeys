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
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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

/// Atomically replace the file at `path` with whatever `write` puts into a
/// same-directory temporary file.
///
/// Creates the temporary file, hands it to `write` to fill, flushes it, then
/// renames the temporary file over the destination in a single step. The
/// existing destination is never deleted before replacement; if any step
/// fails, the temporary file is removed and the destination is left untouched.
/// A transient lock on the destination (antivirus, indexer) is retried briefly.
pub(crate) fn replace_file_atomically_with(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> Result<(), CoreError>,
) -> Result<(), CoreError> {
    let parent = path
        .parent()
        .ok_or_else(|| CoreError::from("Path must have a parent directory"))?;
    let tmp_path = make_temp_path(parent, path)?;

    let write_result = (|| -> Result<(), CoreError> {
        {
            let mut file = fs::File::create(&tmp_path).map_err(|error| {
                with_context(error, format!("Failed to create temp file at {tmp_path:?}"))
            })?;
            write(&mut file).map_err(|error| match error {
                CoreError::Io(inner) => {
                    with_context(inner, format!("Failed to write temp file at {tmp_path:?}"))
                }
                error => error,
            })?;
            file.sync_all().map_err(|error| {
                with_context(error, format!("Failed to flush temp file at {tmp_path:?}"))
            })?;
        }

        replace_temp_file_with_retry(&tmp_path, path).map_err(|error| {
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

/// Atomically replace the file at `path` with `bytes`.
///
/// Writes the bytes to a same-directory temporary file, flushes it, then renames
/// the temporary file over the destination in a single step. The existing
/// destination is never deleted before replacement; if the rename fails, the
/// temporary file is removed and the destination is left untouched.
pub fn replace_file_atomically(path: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    replace_file_atomically_with(path, |file| Ok(file.write_all(bytes)?))
}

/// How many tries the replace step gets and how long each retry pause is when
/// a transient lock holds the destination; the pauses add up to ~200 ms, enough
/// for an antivirus scan or an indexer pass to finish without a user noticing.
const REPLACE_ATTEMPTS: u32 = 5;
const REPLACE_RETRY_PAUSE: Duration = Duration::from_millis(50);

/// Whether the error is a transient denial from antivirus, indexing or backup
/// software briefly holding the file without `FILE_SHARE_DELETE`:
/// `ERROR_ACCESS_DENIED` (5) or `ERROR_SHARING_VIOLATION` (32). Everything else —
/// a missing parent, a directory in the way, a truly forbidding ACL — is fatal
/// and is reported without any retries.
fn is_transient_lock_error(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::PermissionDenied
        || matches!(error.raw_os_error(), Some(5 | 32))
}

/// Try the replace, pause and try again while the failure is a transient lock;
/// the first fatal error — or the last attempt's error — comes back as it is.
fn retry_while_transient_locked(
    mut replace: impl FnMut() -> std::io::Result<()>,
    mut pause: impl FnMut(),
) -> std::io::Result<()> {
    let mut attempt = 1;
    loop {
        match replace() {
            Ok(()) => return Ok(()),
            Err(error) if attempt < REPLACE_ATTEMPTS && is_transient_lock_error(&error) => {
                pause();
                attempt += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

/// [`replace_temp_file`] with the transient-lock retries; see [`REPLACE_ATTEMPTS`].
fn replace_temp_file_with_retry(tmp_path: &Path, path: &Path) -> std::io::Result<()> {
    retry_while_transient_locked(
        || replace_temp_file(tmp_path, path),
        || std::thread::sleep(REPLACE_RETRY_PAUSE),
    )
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
    .map_err(|error| io_error_preserving_win32_code(error.code(), error.to_string()))
}

/// An I/O error keeping the Win32 error code of an `HRESULT`, so transient lock
/// errors (`ERROR_SHARING_VIOLATION` and friends) stay recognizable by their raw
/// code; HRESULTs that are not Win32 errors keep just the message.
#[cfg(windows)]
fn io_error_preserving_win32_code(code: windows::core::HRESULT, message: String) -> std::io::Error {
    // `HRESULT_FROM_WIN32` packs the Win32 code into the low bits, facility 7.
    if (code.0 >> 16) & 0x1FFF == 7 {
        std::io::Error::from_raw_os_error(code.0 & 0xFFFF)
    } else {
        std::io::Error::other(message)
    }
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

    #[cfg(windows)]
    #[test]
    fn a_target_lock_that_lifts_during_the_retries_is_ridden_out() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, "old").unwrap();

        // Another program lets go of the file halfway through the retry pauses.
        let lock = crate::test_support::hold_without_delete(&path);
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(REPLACE_RETRY_PAUSE * 2);
            drop(lock);
        });

        let result = replace_file_atomically(&path, b"new");
        releaser.join().unwrap();

        assert!(result.is_ok(), "the replace must survive a lifting lock");
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert!(tmp_files(dir.path()).is_empty());
    }

    // ---- transient lock retries ----

    #[test]
    fn lock_errors_are_transient_but_the_rest_is_fatal() {
        let lock_error = |code: i32| std::io::Error::from_raw_os_error(code);
        // 5 = ERROR_ACCESS_DENIED, 32 = ERROR_SHARING_VIOLATION.
        assert!(is_transient_lock_error(&lock_error(5)));
        assert!(is_transient_lock_error(&lock_error(32)));
        // 2 = ERROR_FILE_NOT_FOUND; an error with no OS code has no lock behind it.
        assert!(!is_transient_lock_error(&lock_error(2)));
        assert!(!is_transient_lock_error(&std::io::Error::other(
            "no OS code"
        )));
    }

    #[test]
    fn a_sharing_violation_is_ridden_out_on_a_later_try() {
        let mut failures_left = 2;
        let mut pauses = 0;

        let result = retry_while_transient_locked(
            || {
                if failures_left == 0 {
                    return Ok(());
                }
                failures_left -= 1;
                Err(std::io::Error::from_raw_os_error(32))
            },
            || pauses += 1,
        );

        assert!(result.is_ok());
        assert_eq!(failures_left, 0, "success expected on the third try");
        assert_eq!(pauses, 2, "one pause per retried attempt");
    }

    #[test]
    fn access_denied_is_retried_until_the_last_try_succeeds() {
        let mut failures_left = REPLACE_ATTEMPTS - 1;

        let result = retry_while_transient_locked(
            || {
                if failures_left == 0 {
                    return Ok(());
                }
                failures_left -= 1;
                Err(std::io::Error::from_raw_os_error(5))
            },
            || {},
        );

        assert!(result.is_ok());
        assert_eq!(failures_left, 0, "success expected on the last try");
    }

    #[test]
    fn a_fatal_error_is_reported_without_retries() {
        let mut attempts = 0;

        let result = retry_while_transient_locked(
            || {
                attempts += 1;
                Err(std::io::Error::from_raw_os_error(2))
            },
            || panic!("a fatal error must not pause"),
        );

        assert!(result.is_err());
        assert_eq!(attempts, 1, "a fatal error must not be retried");
    }

    #[test]
    fn running_out_of_attempts_reports_the_lock_error() {
        let mut attempts = 0;

        let result = retry_while_transient_locked(
            || {
                attempts += 1;
                Err(std::io::Error::from_raw_os_error(32))
            },
            || {},
        );

        let error = result.unwrap_err();
        assert_eq!(error.raw_os_error(), Some(32), "the lock error comes back");
        assert_eq!(attempts, REPLACE_ATTEMPTS, "every try must be spent");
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
