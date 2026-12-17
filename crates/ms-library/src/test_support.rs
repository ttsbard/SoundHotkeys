//! Stands-ins for what other programs do to files, for the tests of this crate.

use std::{fs, path::Path};

/// Hold the file open the way another program does (a media player, an editor): readable, but
/// without delete sharing, so it can be neither moved nor replaced while the handle lives.
#[cfg(windows)]
pub fn hold_without_delete(path: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 0x1;
    fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .unwrap()
}

/// The names of the entries of a folder, sorted; empty when there is no such folder.
pub fn list_dir(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}
