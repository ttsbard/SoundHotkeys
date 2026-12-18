//! Starting the application with Windows (`docs/roadmaps/07-startup-and-window.md`).
//!
//! The entry is kept in the registry of the current user, `HKCU`, where no elevation is
//! needed: `Software\Microsoft\Windows\CurrentVersion\Run` holds the command, and
//! `Explorer\StartupApproved\Run` holds the switch the user works from the Settings app or
//! the Task Manager. The command is the application with [`AUTOSTART_ARG`], so that a launch
//! Windows made is known from a launch the user did, and a start by hand never hides the
//! window.
//!
//! [`status`] reads the two keys together, for the state of the autostart as it really is:
//! what the application itself wrote, what the user switched off there, and an entry that
//! points at another path of the application — after a move, say. The choice of the user is
//! not worked around: switching the autostart on here clears a block, for that switch is the
//! choice made again, and nothing else of the registry is written.
//!
//! The two keys are only touched on Windows, and never in a test: what a test checks is the
//! logic around them, which is all of [`run_command`], [`is_own_command`],
//! [`approved_allows`], [`status`] and [`is_autostart_launch`].

/// The argument the entry of the autostart launches the application with, so that a launch
/// Windows made is known from one the user did.
pub const AUTOSTART_ARG: &str = "--autostart";

/// The name the entry of the application is kept under, in `Run` and in `StartupApproved\Run`.
pub const VALUE_NAME: &str = "SoundHotkeys";

/// Whether this launch was made by Windows, out of the entry of the autostart. A launch by
/// hand — one without the argument — always shows the window.
pub fn is_autostart_launch(args: impl IntoIterator<Item = impl AsRef<str>>) -> bool {
    args.into_iter()
        .any(|argument| argument.as_ref() == AUTOSTART_ARG)
}

/// The command `Run` keeps for the application: the path of the executable, quoted — a path
/// with spaces in it is more than one word to `CreateProcess` otherwise — and the argument of
/// an autostart launch.
pub fn run_command(exe: &str) -> String {
    format!("\"{exe}\" {AUTOSTART_ARG}")
}

/// Whether the command saved in `Run` is the application's own, the executable it names being
/// the one running now. An entry saved for another path — the application has moved, say —
/// is not: it launches what may not be there any more, and counts as nothing registered
/// ([`Status::StalePath`]).
pub fn is_own_command(saved: &str, exe: &str) -> bool {
    let saved = saved.trim();
    let path = if let Some(rest) = saved.strip_prefix('"') {
        // Quoted: the path is up to the closing quote, however many spaces are in it.
        let end = rest.find('"').unwrap_or(rest.len());
        &rest[..end]
    } else {
        // Unquoted, as a version or a hand might have saved: up to the argument, which a
        // space introduces (" --autostart", say) — a slash of a path has none before it.
        // A path with spaces in it does not survive this, and is not its own.
        let cut = saved
            .find(" -")
            .or_else(|| saved.find(" /"))
            .unwrap_or(saved.len());
        saved[..cut].trim_end()
    };
    // The paths of Windows are without a case, and the slash either of the two kinds names.
    path.eq_ignore_ascii_case(exe) || path.replace('/', "\\").eq_ignore_ascii_case(exe)
}

/// What `StartupApproved\Run` says of the entry. The blob is the flag of the switch and the
/// time it was last worked; the low bit of the flag says the entry is switched off. Nothing
/// there, or a flag without the bit: the entry stands as it is registered.
pub fn approved_allows(approved: &[u8]) -> bool {
    approved.is_empty() || approved[0] & 1 == 0
}

/// What the registry says of the autostart, as the two keys hold it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Nothing registered: the application does not start with Windows.
    Off,
    /// Registered for the executable running now, and not switched off: it does.
    On,
    /// Registered, and switched off by the user, from the Settings app or the Task Manager.
    /// The choice of the user: nothing of the application's works it around — switching the
    /// autostart on in its settings is what clears it.
    Blocked,
    /// Registered, but for another path of the executable: after a move, say. It launches
    /// what may not be there any more, and is as good as nothing registered; switching the
    /// autostart on writes the path that runs now over it.
    StalePath {
        /// The path the entry was saved with.
        saved: Box<str>,
    },
}

/// What the registry says, given what the two keys hold: the command of `Run`, if there is
/// one, the blob of `StartupApproved\Run`, if there is one, and the executable running now.
pub fn status(run: Option<&str>, approved: Option<&[u8]>, exe: &str) -> Status {
    let Some(run) = run else {
        return Status::Off;
    };
    if let Some(blob) = approved {
        if !approved_allows(blob) {
            return Status::Blocked;
        }
    }
    if is_own_command(run, exe) {
        Status::On
    } else {
        Status::StalePath { saved: run.into() }
    }
}

// =====================================================================================
// The registry, on Windows
// =====================================================================================

#[cfg(windows)]
mod registry {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS, WIN32_ERROR,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
        RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_BINARY,
        REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, REG_SZ, REG_VALUE_TYPE,
    };

    use super::{run_command, status, Status, VALUE_NAME};

    /// `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, where the command is kept.
    const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    /// `HKCU\...\Explorer\StartupApproved\Run`, where the switch of the user is kept.
    const APPROVED_KEY: &str =
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";

    /// A key of `HKCU` open for reading or writing, closed when it goes out of scope.
    struct OpenKey(HKEY);

    impl OpenKey {
        /// Opens the key of `HKCU`: `None` when there is none, which for both keys of the
        /// autostart is the ordinary state of a machine that has not used it yet.
        fn open(path: &str, wanted: REG_SAM_FLAGS) -> Result<Option<Self>, String> {
            let mut key = HKEY::default();
            let wide_path = wide(path);
            let result = unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(wide_path.as_ptr()),
                    0,
                    wanted,
                    &mut key,
                )
            };
            if result == ERROR_FILE_NOT_FOUND {
                return Ok(None);
            }
            say(result, &format!("{path} could not be opened"))?;
            Ok(Some(Self(key)))
        }

        /// Opens the key of `HKCU`, and makes it when it is not there.
        fn create(path: &str, wanted: REG_SAM_FLAGS) -> Result<Self, String> {
            let mut key = HKEY::default();
            let wide_path = wide(path);
            say(
                unsafe {
                    RegCreateKeyExW(
                        HKEY_CURRENT_USER,
                        PCWSTR(wide_path.as_ptr()),
                        0,
                        PCWSTR::null(),
                        REG_OPTION_NON_VOLATILE,
                        wanted,
                        None,
                        &mut key,
                        None,
                    )
                },
                &format!("{path} could not be created"),
            )?;
            Ok(Self(key))
        }

        /// The value `name`, as bytes: `None` when there is none.
        fn value(&self, name: &str, kind: REG_VALUE_TYPE) -> Result<Option<Vec<u8>>, String> {
            let wide_name = wide(name);
            let name = PCWSTR(wide_name.as_ptr());
            let mut saved_kind = REG_VALUE_TYPE(0);
            let mut size = 0u32;
            let mut result = unsafe {
                RegQueryValueExW(
                    self.0,
                    name,
                    None,
                    Some(&mut saved_kind),
                    None,
                    Some(&mut size),
                )
            };
            if result == ERROR_FILE_NOT_FOUND {
                return Ok(None);
            }
            if result != ERROR_SUCCESS {
                return Err(format!(
                    "the value {VALUE_NAME:?} could not be measured: {result:?}"
                ));
            }
            if saved_kind != kind {
                return Err(format!(
                    "the value {VALUE_NAME:?} is of another kind than expected: {saved_kind:?}"
                ));
            }
            // What the key holds may change between the measure and the read; a read that
            // finds the value longer than it was is tried again, a few times at most.
            let mut data = vec![0u8; size as usize];
            for _ in 0..3 {
                result = unsafe {
                    RegQueryValueExW(
                        self.0,
                        name,
                        None,
                        None,
                        Some(data.as_mut_ptr()),
                        Some(&mut size),
                    )
                };
                if result == ERROR_SUCCESS {
                    data.truncate(size as usize);
                    return Ok(Some(data));
                }
                if result != ERROR_MORE_DATA {
                    return Err(format!(
                        "the value {VALUE_NAME:?} could not be read: {result:?}"
                    ));
                }
                data.resize(size as usize, 0);
            }
            Err(format!(
                "the value {VALUE_NAME:?} did not hold still to be read"
            ))
        }

        /// Writes the value `name`, as bytes, over what is there.
        fn set_value(&self, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> Result<(), String> {
            let wide_name = wide(name);
            say(
                unsafe { RegSetValueExW(self.0, PCWSTR(wide_name.as_ptr()), 0, kind, Some(data)) },
                &format!("the value {name:?} could not be written"),
            )
        }

        /// Takes the value `name` away. `Ok` when there was none to begin with.
        fn delete_value(&self, name: &str) -> Result<(), String> {
            let wide_name = wide(name);
            let result = unsafe { RegDeleteValueW(self.0, PCWSTR(wide_name.as_ptr())) };
            if result == ERROR_FILE_NOT_FOUND {
                return Ok(());
            }
            say(result, &format!("the value {name:?} could not be deleted"))
        }
    }

    impl Drop for OpenKey {
        fn drop(&mut self) {
            // A key that stays open is no harm; the error is not thrown at the user.
            let _ = unsafe { RegCloseKey(self.0) };
        }
    }

    /// A text as the null-terminated UTF-16 the registry API asks for.
    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// An answer of the registry that is not success, as the error the user is told.
    fn say(result: WIN32_ERROR, what: &str) -> Result<(), String> {
        if result == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("{what}: {result:?}"))
        }
    }

    /// The command of `Run` as bytes, the way `REG_SZ` keeps it.
    fn as_sz(text: &str) -> Vec<u8> {
        wide(text)
            .into_iter()
            .flat_map(|unit| unit.to_le_bytes())
            .collect()
    }

    /// The text of a `REG_SZ`, its trailing zeros gone.
    fn as_text(data: &[u8]) -> String {
        let units: Vec<u16> = data
            .chunks_exact(2)
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
            .take_while(|&unit| unit != 0)
            .collect();
        String::from_utf16_lossy(&units)
    }

    /// The command of `Run` for the application, if there is one.
    fn run_command_saved() -> Result<Option<String>, String> {
        let Some(key) = OpenKey::open(RUN_KEY, KEY_QUERY_VALUE)? else {
            return Ok(None);
        };
        Ok(key.value(VALUE_NAME, REG_SZ)?.map(|data| as_text(&data)))
    }

    /// The blob of `StartupApproved\Run` for the application, if there is one. The key is
    /// not there until something worked the switch once, and neither is the value.
    fn approved_blob() -> Result<Option<Vec<u8>>, String> {
        let Some(key) = OpenKey::open(APPROVED_KEY, KEY_QUERY_VALUE)? else {
            return Ok(None);
        };
        key.value(VALUE_NAME, REG_BINARY)
    }

    /// The state of the autostart as the registry has it now.
    pub fn status_now() -> Result<Status, String> {
        let exe = std::env::current_exe()
            .map_err(|error| format!("the path of the application is not known: {error}"))?;
        let run = run_command_saved()?;
        let approved = approved_blob()?;
        Ok(status(
            run.as_deref(),
            approved.as_deref(),
            &exe.to_string_lossy(),
        ))
    }

    /// Registers the autostart for the executable running now: the command of `Run`, and the
    /// switch of the user cleared — turning the autostart on here is the choice made again,
    /// whatever the Task Manager said before.
    pub fn enable() -> Result<(), String> {
        let exe = std::env::current_exe()
            .map_err(|error| format!("the path of the application is not known: {error}"))?;
        let command = run_command(&exe.to_string_lossy());
        let key = OpenKey::create(RUN_KEY, KEY_SET_VALUE)?;
        key.set_value(VALUE_NAME, REG_SZ, &as_sz(&command))?;
        drop(key);
        clear_block()
            .map_err(|error| format!("the switch of Windows could not be cleared: {error}"))
    }

    /// Takes the autostart away: the command of `Run` gone, and the switch of the user with
    /// it. Nothing registered is nothing to do.
    pub fn disable() -> Result<(), String> {
        let Some(key) = OpenKey::open(RUN_KEY, KEY_SET_VALUE)? else {
            return Ok(());
        };
        key.delete_value(VALUE_NAME)?;
        drop(key);
        if let Err(error) = clear_block() {
            // The autostart is off already; a switch that would not go is said in the log,
            // and nothing is thrown at the user for it.
            log::warn!("The StartupApproved entry could not be removed: {error}");
        }
        Ok(())
    }

    /// Takes the blob of `StartupApproved\Run` away: an entry without it is one that stands
    /// as registered. Nothing there is nothing to clear.
    fn clear_block() -> Result<(), String> {
        let Some(key) = OpenKey::open(APPROVED_KEY, KEY_SET_VALUE)? else {
            return Ok(());
        };
        key.delete_value(VALUE_NAME)
    }

    #[cfg(test)]
    mod tests {
        use super::super::{approved_allows, is_own_command, run_command, status, Status};

        /// Whether a command is the application's own, the paths of Windows without a case.
        #[test]
        fn a_command_with_spaces_is_quoted_and_read_back() {
            let exe = "C:\\Program Files\\SoundHotkeys\\SoundHotkeys.exe";
            assert_eq!(
                run_command(exe),
                "\"C:\\Program Files\\SoundHotkeys\\SoundHotkeys.exe\" --autostart"
            );
            assert!(is_own_command(&run_command(exe), exe));
            // The paths of Windows are without a case.
            assert!(is_own_command(&run_command(exe), &exe.to_lowercase()));
            assert!(!is_own_command(
                &run_command(exe),
                "C:\\other\\SoundHotkeys.exe"
            ));
        }

        /// An entry without quotes, as a hand or a tool might have saved, is read as far as
        /// the argument; one for another path is not the application's own.
        #[test]
        fn an_unquoted_command_is_read_up_to_its_argument() {
            let exe = "C:\\Tools\\SoundHotkeys.exe";
            assert!(is_own_command(
                "C:\\Tools\\SoundHotkeys.exe --autostart",
                exe
            ));
            assert!(
                is_own_command("C:/tools/soundhotkeys.exe", exe),
                "a slash either way names"
            );
            assert!(!is_own_command("C:\\Tools\\Other.exe --autostart", exe));
            assert!(!is_own_command("", exe));
            // Quoted, the spaces are of the path, and the path is read whole.
            assert!(!is_own_command(
                "\"C:\\Program Files\\Other\\SoundHotkeys.exe\" --autostart",
                "C:\\Program Files\\SoundHotkeys\\SoundHotkeys.exe"
            ));
        }

        /// The switch of the user: the low bit of the flag says a disabled entry, and what is
        /// missing or empty stands as registered.
        #[test]
        fn the_switch_of_the_user_is_read_from_its_blob() {
            assert!(approved_allows(&[]), "nothing of a flag");
            assert!(
                approved_allows(&[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
                "on, as Windows writes it"
            );
            assert!(
                !approved_allows(&[3, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]),
                "off, with the time of it"
            );
            assert!(!approved_allows(&[1]), "off, however short the blob");
        }

        /// What the two keys say together: nothing, on, the switch of the user, or an entry
        /// for another path.
        #[test]
        fn the_state_is_read_from_the_two_keys_together() {
            let exe = "C:\\App\\SoundHotkeys.exe";
            let command = run_command(exe);
            assert_eq!(status(None, None, exe), Status::Off);
            assert_eq!(
                status(Some(&command), None, exe),
                Status::On,
                "registered, and no switch to say otherwise"
            );
            assert_eq!(
                status(
                    Some(&command),
                    Some(&[3, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0]),
                    exe
                ),
                Status::Blocked,
                "the switch of the user is the choice, whatever the path says"
            );
            assert_eq!(
                status(Some(&command), Some(&[]), exe),
                Status::On,
                "an empty blob is no switch"
            );
            assert_eq!(
                status(Some(&command), None, "D:\\Moved\\SoundHotkeys.exe"),
                Status::StalePath {
                    saved: command.clone().into()
                },
                "an entry for another path launches what may not be there"
            );
            assert_eq!(
                status(Some("no quotes here"), None, exe),
                Status::StalePath {
                    saved: "no quotes here".into()
                }
            );
        }

        /// A launch Windows made carries the argument; a launch the user did does not, and
        /// the application shows its window for it.
        #[test]
        fn a_launch_is_known_by_its_argument() {
            use super::super::{is_autostart_launch, AUTOSTART_ARG};
            assert!(is_autostart_launch([
                "C:\\App\\SoundHotkeys.exe",
                "--autostart",
            ]));
            assert!(!is_autostart_launch(["C:\\App\\SoundHotkeys.exe"]));
            assert!(!is_autostart_launch([
                "C:\\App\\SoundHotkeys.exe",
                "--autostart-x"
            ]));
            assert!(is_autostart_launch(vec![AUTOSTART_ARG]));
        }
    }
}

#[cfg(windows)]
pub use registry::{disable, enable, status_now};

/// The autostart of a machine that is not Windows is nothing: nothing is registered, and
/// nothing is asked of the registry. The application is built for Windows; this keeps the
/// rest of the shell from carrying a `cfg` of its own.
#[cfg(not(windows))]
mod none {
    use super::Status;

    pub fn enable() -> Result<(), String> {
        Ok(())
    }

    pub fn disable() -> Result<(), String> {
        Ok(())
    }

    pub fn status_now() -> Result<Status, String> {
        Ok(Status::Off)
    }
}

#[cfg(not(windows))]
pub use none::{disable, enable, status_now};
