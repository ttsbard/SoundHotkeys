//! How two spellings of one path are told for the same file, and which files are sounds.

use std::path::{Path, PathBuf};

/// The audio files the application takes for sounds (`validSoundExts`).
pub const SOUND_EXTENSIONS: [&str; 3] = ["mp3", "wav", "ogg"];

/// Whether an extension matches one of the `wanted` ones, however both are spelled: `MP3` is
/// `mp3`, the way Windows reads file names.
pub fn extension_matches(extension: &str, wanted: &[&str]) -> bool {
    wanted.iter().any(|one| extension.eq_ignore_ascii_case(one))
}

/// Whether a file is a sound the application takes (`Sound.isValidSoundFile`): its extension
/// is one of the [`SOUND_EXTENSIONS`], however it is spelled — `Airhorn.MP3` is one, and so
/// is `Airhorn.mp3`; `Airhorn.mp4` is not.
pub fn is_valid_sound_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension_matches(extension, &SOUND_EXTENSIONS))
}

/// Identifies a path the way the file system does (`destinationKey`), so that two spellings of
/// the same file (another case or separator on Windows) share one identity. The file does not
/// have to exist.
pub fn path_key(path: &Path) -> PathBuf {
    let resolved = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(windows)]
    let resolved = PathBuf::from(lowercase(resolved.as_os_str()));
    resolved
}

/// The text with every letter in lower case: Windows does not tell names apart by case.
#[cfg(windows)]
fn lowercase(text: &std::ffi::OsStr) -> std::ffi::OsString {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let mut wide = Vec::new();
    for unit in char::decode_utf16(text.encode_wide()) {
        match unit {
            Ok(letter) => {
                for lower in letter.to_lowercase() {
                    let mut buffer = [0u16; 2];
                    wide.extend_from_slice(lower.encode_utf16(&mut buffer));
                }
            }
            // A lone surrogate is not a letter: it stays as it is.
            Err(error) => wide.push(error.unpaired_surrogate()),
        }
    }
    std::ffi::OsString::from_wide(&wide)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_extensions_are_taken_in_any_case() {
        for file in [
            "a.mp3",
            "a.MP3",
            "a.Mp3",
            "b.Wav",
            "c.OGG",
            r"D:\Sounds\Airhorn.MP3",
            "archive.tar.wav",
        ] {
            assert!(is_valid_sound_file(Path::new(file)), "{file}");
        }
        // Other extensions stay out in every spelling of them.
        for file in [
            "a.txt", "a.TXT", "a.mp4", "a.flac", "a.FLAC", "a", "a.", ".mp3", ".MP3", "mp3",
        ] {
            assert!(!is_valid_sound_file(Path::new(file)), "{file}");
        }
        assert!(extension_matches("WAV", &["wav", "mp3"]));
        assert!(!extension_matches("flac", &["wav", "mp3"]));
    }

    #[cfg(windows)]
    #[test]
    fn names_are_told_apart_the_way_windows_does() {
        let key = path_key(Path::new(r"D:\Sounds\Airhorn.MP3"));
        assert_eq!(path_key(Path::new(r"d:\sounds\AIRHORN.mp3")), key);
        assert_eq!(path_key(Path::new("D:/Sounds/./Airhorn.MP3")), key);
        assert_ne!(path_key(Path::new(r"D:\Sounds\Airhorn.mp2")), key);
    }

    #[cfg(not(windows))]
    #[test]
    fn names_keep_their_case() {
        assert_eq!(path_key(Path::new("a/b")), path_key(Path::new("a/./b")));
        assert_ne!(path_key(Path::new("a/B")), path_key(Path::new("a/b")));
    }
}
