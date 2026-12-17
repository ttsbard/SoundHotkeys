//! Where the files of the application are, and how a path is read the way the fork read it.

use std::path::PathBuf;

/// The data directory of the user: `%APPDATA%` on Windows. It is the `appData` of the fork's
/// Electron, and so the parent of its profile: `<app data>/MegaSoundboard` is where
/// `ms-library` keeps the three files of the fork, and reads the ones it finds there. `None`
/// when the system has none.
pub fn app_data() -> Option<PathBuf> {
    dirs::config_dir()
}

/// `<app data>/MegaSoundboard`, the folder of the profile.
pub fn profile_dir() -> Option<PathBuf> {
    app_data().map(|dir| dir.join("MegaSoundboard"))
}

/// `<profile>/Logs/app.log`: what the application writes when it has no console.
pub fn log_file() -> Option<PathBuf> {
    profile_dir().map(|dir| dir.join("Logs").join("app.log"))
}

/// The separators a path can be written with on Windows.
const SEPARATORS: [char; 2] = ['\\', '/'];

/// The last part of a path (`path.basename` of Node on Windows): after the last separator,
/// with the separators at the end left out.
pub fn file_name(path: &str) -> &str {
    let trimmed = path.trim_end_matches(SEPARATORS);
    let start = trimmed
        .rfind(SEPARATORS)
        .map_or(0, |separator| separator + 1);
    &trimmed[start..]
}

/// The extension of a path with its dot (`path.extname`): the last dot of the file name that
/// does not start it. Empty when there is none.
pub fn extension(path: &str) -> &str {
    let name = file_name(path);
    match name.rfind('.') {
        Some(0) | None => "",
        Some(dot) => &name[dot..],
    }
}

/// The file name without its extension (`Utils.getNameFromFile`): what a sound, or a
/// soundboard made from a folder, is named after.
pub fn name_from_path(path: &str) -> &str {
    let name = file_name(path);
    let extension = extension(path);
    &name[..name.len() - extension.len()]
}

/// Whether a path names a file of one of the `extensions`, as they are spelled: `Airhorn.MP3`
/// is not among `mp3`.
pub fn has_extension(path: &str, extensions: &[&str]) -> bool {
    let found = extension(path);
    found.len() > 1 && extensions.contains(&&found[1..])
}

/// A path with the separators of the platform, as `Utils.parsePath` leaves it: the directory
/// joined with the file name, without the separators in excess and without `.` on the way. The
/// separators are Windows', whatever the platform: the paths are shown, and compared, as the
/// fork's were. `None` for a bare file name, which is not a location.
pub fn parse_path(path: &str) -> Option<String> {
    let path = path.replace('/', "\\");
    let (root, rest) = split_root(&path);
    let mut parts: Vec<&str> = rest
        .split('\\')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    let file = parts.pop()?;
    if root.is_empty() && parts.is_empty() {
        return None;
    }

    let mut parsed = String::from(root);
    for part in parts {
        if !parsed.is_empty() && !parsed.ends_with(['\\', ':']) {
            parsed.push('\\');
        }
        parsed.push_str(part);
    }
    if !parsed.is_empty() && !parsed.ends_with(['\\', ':']) {
        parsed.push('\\');
    }
    parsed.push_str(file);
    Some(parsed)
}

/// The root of a path: the drive with its separator (`C:\`), a drive on its own (`C:`), the
/// start of the disk (`\`), or a share (`\\server\share`). What comes after it is returned
/// apart, and the whole path when there is no root.
fn split_root(path: &str) -> (&str, &str) {
    let bytes = path.as_bytes();
    // A drive, with its separator when it has one.
    if bytes.get(1) == Some(&b':') {
        return match bytes.get(2) {
            Some(b'\\') => (&path[..3], &path[3..]),
            _ => (&path[..2], &path[2..]),
        };
    }
    match bytes.first() {
        Some(b'\\') => match bytes.get(1) {
            // A share: its first two parts belong to the root.
            Some(b'\\') => {
                let server = path[2..].find('\\').map_or(path.len(), |at| 2 + at);
                let share = path[server..]
                    .find('\\')
                    .map_or(path.len(), |at| server + at);
                (&path[..share], &path[share..])
            }
            // The start of the disk.
            _ => (&path[..1], &path[1..]),
        },
        _ => ("", path),
    }
}

#[cfg(test)]
mod tests {
    use super::{extension, file_name, has_extension, name_from_path, parse_path};

    #[test]
    fn file_names_are_what_node_makes_of_them() {
        assert_eq!(file_name(r"C:\Sounds\airhorn.mp3"), "airhorn.mp3");
        assert_eq!(file_name("D:/Sounds/airhorn.mp3"), "airhorn.mp3");
        assert_eq!(file_name(r"C:\Sounds\"), "Sounds");
        assert_eq!(file_name(""), "");
        assert_eq!(file_name("\\"), "");
        assert_eq!(file_name("airhorn.mp3"), "airhorn.mp3");
    }

    #[test]
    fn extensions_start_with_the_dot_that_does_not_start_the_name() {
        assert_eq!(extension("archive.tar.gz"), ".gz");
        assert_eq!(extension(".bashrc"), "");
        assert_eq!(extension("a."), ".");
        // A dot in the name of a folder is no extension of the file.
        assert_eq!(extension(r"C:\Sounds.\airhorn.mp3"), ".mp3");
        assert_eq!(extension(r"C:\Sounds.\airhorn"), "");
        assert_eq!(extension("noextension"), "");
        assert!(!has_extension("Airhorn.MP3", &["mp3"]));
        assert!(has_extension("D:\\a\\b.ogg", &["mp3", "wav", "ogg"]));
    }

    #[test]
    fn names_are_the_file_name_without_the_extension() {
        assert_eq!(name_from_path(r"C:\Sounds\airhorn.mp3"), "airhorn");
        assert_eq!(name_from_path("archive.tar.gz"), "archive.tar");
        assert_eq!(name_from_path(".bashrc"), ".bashrc");
    }

    #[test]
    fn paths_are_joined_like_node_joins_them() {
        assert_eq!(
            parse_path(r"C:\Sounds\airhorn.mp3").as_deref(),
            Some(r"C:\Sounds\airhorn.mp3")
        );
        assert_eq!(
            parse_path("D:/a//b/./c.mp3").as_deref(),
            Some(r"D:\a\b\c.mp3")
        );
        assert_eq!(
            parse_path(r"\\server\share\sounds\.\a.mp3").as_deref(),
            Some(r"\\server\share\sounds\a.mp3")
        );
        assert_eq!(parse_path(r"C:\").as_deref(), None);
        assert_eq!(parse_path("C:").as_deref(), None);
        // A file at the start of the disk, and one on a drive without a directory.
        assert_eq!(parse_path("/airhorn.mp3").as_deref(), Some(r"\airhorn.mp3"));
        assert_eq!(
            parse_path("C:airhorn.mp3").as_deref(),
            Some("C:airhorn.mp3")
        );
    }

    #[test]
    fn a_bare_file_name_is_not_a_location() {
        assert_eq!(parse_path("airhorn.mp3"), None);
        assert_eq!(parse_path(""), None);
        assert_eq!(parse_path("a\\b.mp3").as_deref(), Some(r"a\b.mp3"));
        // What goes up a directory stays as it is: `path.join` does not resolve it.
        assert_eq!(parse_path("a\\..\\b.mp3").as_deref(), Some(r"a\..\b.mp3"));
    }
}
