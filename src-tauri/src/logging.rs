//! A log file: what an application without a console leaves behind.
//!
//! One file, `<profile>/logs/SoundHotkeys.log`, in UTC. Once it is past [`MAX_BYTES`] it is moved to
//! `soundHotkeys.old.log`, which replaces the one before it. What is logged is chosen by `RUST_LOG`, as
//! `env_logger` reads it (`debug`, `ms_audio=trace`); without it, `Info`, and `Debug` in a
//! debug build. The line is also written to the standard error, for `cargo tauri dev`.

use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};

use log::{Level, LevelFilter, Metadata, Record};

/// The most one log file holds before it is moved aside.
const MAX_BYTES: u64 = 2 * 1024 * 1024;

/// The logger, which lives as long as the process: `log` holds a reference to it.
static LOGGER: OnceLock<Logger> = OnceLock::new();

/// Starts logging to `file`. A file that cannot be opened costs the file, not the application:
/// the line still goes to the standard error.
pub fn init(file: &Path) {
    let logger = LOGGER.get_or_init(|| Logger {
        file: Mutex::new(open(file)),
        filter: Filter::from_env().unwrap_or_default(),
    });
    if log::set_logger(logger).is_ok() {
        log::set_max_level(LevelFilter::Trace);
    }
}

struct Logger {
    file: Mutex<Option<LogFile>>,
    filter: Filter,
}

struct LogFile {
    path: PathBuf,
    file: File,
    /// How much is in the file, give or take a line.
    written: u64,
}

impl log::Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        self.filter.allows(metadata.level(), metadata.target())
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!(
            "{} [{}] {}: {}\n",
            timestamp(),
            record.level(),
            record.target(),
            record.args()
        );
        let _ = std::io::stderr().write_all(line.as_bytes());

        let mut slot = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(log) = slot.as_mut() {
            if log.written >= MAX_BYTES {
                rotate(log);
            }
            if log.file.write_all(line.as_bytes()).is_ok() {
                log.written += line.len() as u64;
            }
        }
    }

    fn flush(&self) {
        if let Some(log) = self
            .file
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
        {
            let _ = log.file.flush();
        }
    }
}

/// The file as it is found: a new one when there is none, and the old one moved aside when the
/// file has grown past [`MAX_BYTES`].
fn open(path: &Path) -> Option<LogFile> {
    let written = fs::metadata(path)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    if written >= MAX_BYTES {
        let _ = fs::rename(path, path.with_file_name("soundHotkeys.old.log"));
    }
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()?;
    Some(LogFile {
        path: path.to_path_buf(),
        file,
        written: fs::metadata(path)
            .map(|metadata| metadata.len())
            .unwrap_or(0),
    })
}

fn rotate(log: &mut LogFile) {
    let _ = fs::rename(&log.path, log.path.with_file_name("soundHotkeys.old.log"));
    // The old file stays open when a new one cannot be made: it goes on taking the lines.
    if let Ok(file) = OpenOptions::new().create(true).append(true).open(&log.path) {
        log.file = file;
    }
    log.written = 0;
}

/// Which lines are logged: the level of a target, or the level of everything.
#[derive(Debug, Clone)]
struct Filter {
    default: LevelFilter,
    targets: Vec<(String, LevelFilter)>,
}

impl Filter {
    fn from_env() -> Option<Self> {
        let value = std::env::var("RUST_LOG").ok()?;
        let mut filter = Self {
            default: LevelFilter::Off,
            targets: Vec::new(),
        };
        for directive in value.split(',') {
            let directive = directive.trim();
            if directive.is_empty() {
                continue;
            }
            let (target, level) = directive
                .split_once('=')
                .map_or((None, directive), |(target, level)| (Some(target), level));
            let Some(level) = parse_level(level.trim()) else {
                continue;
            };
            match target {
                None => filter.default = level,
                Some(target) => filter.targets.push((target.trim().to_owned(), level)),
            }
        }
        Some(filter)
    }

    fn allows(&self, level: Level, target: &str) -> bool {
        let of_target = self
            .targets
            .iter()
            .filter(|(prefix, _)| target.starts_with(prefix.as_str()))
            .map(|(_, level)| *level)
            .max()
            .unwrap_or(self.default);
        level <= of_target
    }
}

impl Default for Filter {
    fn default() -> Self {
        Self {
            default: if cfg!(debug_assertions) {
                LevelFilter::Debug
            } else {
                LevelFilter::Info
            },
            targets: Vec::new(),
        }
    }
}

fn parse_level(text: &str) -> Option<LevelFilter> {
    match text.to_ascii_lowercase().as_str() {
        "off" => Some(LevelFilter::Off),
        "error" => Some(LevelFilter::Error),
        "warn" => Some(LevelFilter::Warn),
        "info" => Some(LevelFilter::Info),
        "debug" => Some(LevelFilter::Debug),
        "trace" => Some(LevelFilter::Trace),
        _ => None,
    }
}

/// The moment in UTC, as `2026-12-16 18:04:05.123`.
fn timestamp() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let (year, month, day) = civil_from_days((now.as_secs() / 86_400) as i64);
    let clock = now.as_secs() % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}.{:03}",
        clock / 3_600,
        clock / 60 % 60,
        clock % 60,
        now.subsec_millis()
    )
}

/// The date of a day count since the Unix epoch (Howard Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = (shifted - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_pointer = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_pointer + 2) / 5 + 1) as u32;
    let month = if month_pointer < 10 {
        month_pointer + 3
    } else {
        month_pointer - 9
    } as u32;
    (
        year_of_era as i64 + era * 400 + i64::from(month <= 2),
        month,
        day,
    )
}

#[cfg(test)]
mod tests {
    use super::{civil_from_days, Filter};
    use log::{Level, LevelFilter};

    /// `RUST_LOG` is read once for the process, and the tests share it: a filter is built by
    /// hand where one is needed.
    fn filter(default: LevelFilter, targets: &[(&str, LevelFilter)]) -> Filter {
        Filter {
            default,
            targets: targets
                .iter()
                .map(|(prefix, level)| (prefix.to_string(), *level))
                .collect(),
        }
    }

    #[test]
    fn the_days_since_the_epoch_are_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_000), (2022, 1, 8));
        assert_eq!(civil_from_days(20_803), (2026, 12, 16));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
    }

    #[test]
    fn a_target_logs_from_its_level_and_everything_else_from_the_default() {
        let filter = filter(LevelFilter::Info, &[("ms_audio", LevelFilter::Trace)]);
        assert!(filter.allows(Level::Debug, "ms_audio::mixer"));
        assert!(!filter.allows(Level::Debug, "ms_playback::engine"));
        assert!(filter.allows(Level::Warn, "ms_playback::engine"));
        // What is not under a target of its own logs from the default level.
        assert!(filter.allows(Level::Error, ""));
        assert!(!filter.allows(Level::Debug, ""));
    }
}
