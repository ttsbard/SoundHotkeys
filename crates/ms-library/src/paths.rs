//! How two spellings of one path are told for the same file.

use std::path::{Path, PathBuf};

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
