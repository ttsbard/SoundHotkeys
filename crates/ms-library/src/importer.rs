//! Importing sounds: moving their files into the sounds location without ever replacing one.
//!
//! What `SoundboardsCache.addSounds` does with the files: a file keeps its name when it is free
//! in the destination, otherwise a counter is appended (`sound.mp3` → `sound (1).mp3`), an
//! existing file is never replaced, and a file that cannot be moved is reported without
//! cancelling the rest of the batch.

use std::{
    collections::HashSet,
    ffi::OsStr,
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock, PoisonError},
};

use ms_core::{
    models::{PlayableNode, SoundData, SoundboardData},
    ports::CoreError,
};
use serde::{Deserialize, Serialize};

use crate::paths::path_key;

/// Number of name candidates tried for one moved file before its import is reported as failed.
const MAX_NAME_ATTEMPTS: usize = 1000;

/// Destination paths held by the imports running at the moment.
static RESERVED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

/// The outcome of an import: the sounds that made it and the files that did not.
#[derive(Debug, Default, PartialEq)]
pub struct ImportResult {
    /// The sounds of the batch that were imported, in its order, each pointing at its file: the
    /// one it was moved to, or its own when nothing was moved. Entries without a path are left
    /// out.
    pub imported: Vec<SoundData>,
    /// The files that could not be moved, one entry each.
    pub failures: Vec<ImportFailure>,
}

impl ImportResult {
    /// The reasons for `soundsAddFailed`: one per failed file, each naming its sound.
    pub fn reports(&self) -> Vec<String> {
        self.failures.iter().map(ToString::to_string).collect()
    }

    /// The error of an import in which nothing could be imported: it lists every failed file.
    /// `None` when the batch needs no report, or when other files made it.
    pub fn all_failed_error(&self) -> Option<CoreError> {
        if self.imported.is_empty() && !self.failures.is_empty() {
            Some(CoreError::from(self.reports().join("\n")))
        } else {
            None
        }
    }
}

/// A file that could not be moved into the sounds location.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportFailure {
    /// The name of the sound the file was imported for.
    pub name: String,
    /// The file, as it was given.
    pub source: PathBuf,
    /// Why, in the words of the file system.
    pub reason: String,
}

impl fmt::Display for ImportFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.name, self.reason)
    }
}

/// Imports sounds into `destination_dir`, moving their files there when `r#move` is set.
///
/// A file keeps its name when it is free there, otherwise a counter is appended
/// (`sound.mp3` → `sound (1).mp3`), and an existing file is never replaced. The file already is
/// at its destination when it comes from there: it is left alone. A file that cannot be moved
/// (it is locked, or it was deleted in the meantime) does not cancel the rest of the batch: the
/// sound is left out and the file is reported in [`ImportResult::failures`].
pub fn import_sounds(sounds: Vec<SoundData>, destination_dir: &Path, r#move: bool) -> ImportResult {
    import(sounds, destination_dir, r#move, &Disk::real())
}

/// What tells a file apart from any other file on the machine, the way the file system tells
/// them apart: another file of the same name, size and date at the same path is another file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileIdentity {
    /// The serial number of the volume the file is on.
    pub volume_serial: u64,
    /// The file's index on that volume: on Windows its high and low parts as one number, on
    /// Unix the inode number. Stored as a string in JSON because `serde_json` tagged enums
    /// buffer through `Content`, which does not support `u128`.
    #[serde(with = "u128_as_str")]
    pub file_index: u128,
}

mod u128_as_str {
    use serde::{de::Error, Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &u128, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u128, D::Error> {
        let s = String::deserialize(deserializer)?;
        s.parse::<u128>().map_err(D::Error::custom)
    }
}

impl FileIdentity {
    /// The identity of the file an open handle is on.
    pub fn of(file: &File) -> io::Result<Self> {
        file_identity_of(file)
    }
}

/// A source file that was imported by move and waits for the library to be saved before it
/// goes: [`finalize_source_delete`] checks that it still is the file that was imported.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingSourceDelete {
    /// The uuid of the sound the file was imported for.
    pub sound_uuid: String,
    /// The file, as it was given.
    pub source: PathBuf,
    /// The file as it is imported: what the sound points at.
    pub destination: PathBuf,
    /// The size the source had when it was imported.
    pub source_size: u64,
    /// The identity the source had when it was imported; `None` when the file system does not tell.
    pub source_identity: Option<FileIdentity>,
    /// The identity the destination had once its file was in place; `None` when the file
    /// system does not tell.
    pub dest_identity: Option<FileIdentity>,
    /// Whether the destination is a hard link of the source: both names, one file. Otherwise
    /// the file was copied.
    pub was_hardlinked: bool,
}

/// What an import brought once its files are in place, before anything is saved: like
/// [`ImportResult`], with the source files of a move that are still where they were.
#[derive(Debug, Default, PartialEq)]
pub struct StagedImport {
    /// The sounds of the batch that were imported, in its order, each pointing at its file.
    pub imported: Vec<SoundData>,
    /// The files that could not be moved, one entry each.
    pub failures: Vec<ImportFailure>,
    /// The originals of the moved files: they go once the library that holds them is saved.
    pub pending_deletes: Vec<PendingSourceDelete>,
}

impl StagedImport {
    /// The reasons for `soundsAddFailed`: one per failed file, each naming its sound.
    pub fn reports(&self) -> Vec<String> {
        self.failures.iter().map(ToString::to_string).collect()
    }
}

/// [`import_sounds`] in two steps, for a library that is saved after the import: the files are
/// linked or copied into `destination_dir` and their originals are left where they are, listed in
/// [`StagedImport::pending_deletes`] for [`finalize_source_delete`] once the library is on disk.
/// A crash in between leaves the original next to its copy, never without the file.
///
/// The names are chosen as [`import_sounds`] chooses them, and a file that cannot be brought
/// over does not cancel the rest of the batch.
pub fn stage_sounds(sounds: Vec<SoundData>, destination_dir: &Path, r#move: bool) -> StagedImport {
    let mut result = StagedImport::default();
    let disk = Disk::real();
    for mut sound in sounds {
        // Synthetic entries without a path must not break the valid part of an import.
        if sound.path.as_os_str().is_empty() {
            continue;
        }
        if r#move {
            match stage_sound(&disk, &sound.path, destination_dir, &sound.base.uuid) {
                Ok(Some((path, pending_delete))) => {
                    sound.path = path;
                    result.pending_deletes.push(pending_delete);
                }
                Ok(None) => {}
                Err(error) => {
                    result.failures.push(ImportFailure {
                        name: sound.base.name.clone(),
                        source: sound.path.clone(),
                        reason: error.to_string(),
                    });
                    continue;
                }
            }
        }
        result.imported.push(sound);
    }
    result
}

/// Brings one file into `destination_dir` without ever replacing an existing file. `Ok(None)`
/// when it is there already. Otherwise returns the path it was brought to and the entry that
/// lets its original go once the import is saved.
fn stage_sound(
    disk: &Disk<'_>,
    source: &Path,
    destination_dir: &Path,
    sound_uuid: &str,
) -> io::Result<Option<(PathBuf, PendingSourceDelete)>> {
    let name = source
        .file_name()
        .ok_or_else(|| io::Error::other(format!("\"{}\" is not a file", source.display())))?;
    // The file already is at its destination, e.g. it was imported again from the sounds location.
    if path_key(source) == path_key(&destination_dir.join(name)) {
        return Ok(None);
    }

    // Taken from an open handle before the file is linked: it is what tells the original apart
    // from a file of the same name that appears at its path later on.
    let (source_size, source_identity) = {
        let file = File::open(source)?;
        (file.metadata()?.len(), FileIdentity::of(&file).ok())
    };

    fs::create_dir_all(destination_dir)?;
    let (destination, was_hardlinked) =
        with_free_name(destination_dir, name, disk.is_free, |destination| {
            link_or_copy(disk, source, destination)
        })?;
    // Read once the file is in place: the name is the import's, so what is there is the import.
    let dest_identity = File::open(&destination)
        .and_then(|file| FileIdentity::of(&file))
        .ok();
    Ok(Some((
        destination.clone(),
        PendingSourceDelete {
            sound_uuid: sound_uuid.to_owned(),
            source: source.to_path_buf(),
            destination,
            source_size,
            source_identity,
            dest_identity,
            was_hardlinked,
        },
    )))
}

/// The identity of the file an open handle is on.
#[cfg(windows)]
fn file_identity_of(file: &File) -> io::Result<FileIdentity> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };

    let mut information = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut information) }?;
    Ok(FileIdentity {
        volume_serial: information.dwVolumeSerialNumber as u64,
        file_index: (u128::from(information.nFileIndexHigh) << 64)
            | u128::from(information.nFileIndexLow),
    })
}

/// The identity of the file an open handle is on: the device and the inode.
#[cfg(not(windows))]
fn file_identity_of(file: &File) -> io::Result<FileIdentity> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata()?;
    Ok(FileIdentity {
        volume_serial: meta.dev(),
        file_index: meta.ino() as u128,
    })
}

/// How large the pieces are in which two files are compared.
const COMPARE_CHUNK: usize = 8 * 1024;

/// Opens the original for the check and the removal in one: with the right to delete it, but
/// held so that no other program renames, writes, or deletes it between the two.
fn open_source_for_delete(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_GENERIC_READ, DELETE and FILE_SHARE_READ of `winnt.h` / `WinBase.h`: no share
        // for writing or deletion, so the file cannot be changed or taken away while held.
        const FILE_GENERIC_READ: u32 = 0x0012_0089;
        const DELETE: u32 = 0x0001_0000;
        const FILE_SHARE_READ: u32 = 0x1;
        OpenOptions::new()
            .read(true)
            .access_mode(FILE_GENERIC_READ | DELETE)
            .share_mode(FILE_SHARE_READ)
            .open(path)
    }
    #[cfg(not(windows))]
    {
        File::open(path)
    }
}

/// Opens the destination file to verify it before deleting the source: held without write or
/// delete sharing so no other program can replace, modify, or remove it until the source is gone.
/// On Windows, `FILE_SHARE_DELETE` is checked per link, so denying it on `destination` protects
/// `destination` without blocking `open_source_for_delete` on a hardlinked `source`.
fn open_destination_for_delete_check(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_GENERIC_READ: u32 = 0x0012_0089;
        const FILE_SHARE_READ: u32 = 0x1;
        OpenOptions::new()
            .read(true)
            .access_mode(FILE_GENERIC_READ)
            .share_mode(FILE_SHARE_READ)
            .open(path)
    }
    #[cfg(not(windows))]
    {
        File::open(path)
    }
}

/// Whether two open files hold the same bytes, read in pieces.
fn same_contents(a: &mut File, b: &mut File) -> io::Result<bool> {
    let mut left = [0u8; COMPARE_CHUNK];
    let mut right = [0u8; COMPARE_CHUNK];
    let (left, right) = (&mut left[..], &mut right[..]);
    loop {
        let read_left = io::Read::read(a, left)?;
        let read_right = io::Read::read(b, right)?;
        if read_left == 0 || read_right == 0 {
            return Ok(read_left == read_right);
        }
        if left[..read_left] != right[..read_right] {
            return Ok(false);
        }
    }
}

/// Removes the original of an imported file, once the import is saved. A source that is gone
/// already is nothing to do; one that is not the file that was imported any more stays, as
/// does one whose imported file is not what the import put there: it is never the import's to
/// delete. The source is deleted through the handle it was checked on.
pub fn finalize_source_delete(entry: &PendingSourceDelete) -> io::Result<()> {
    finalize_source_delete_inner(entry, || {})
}

#[cfg(test)]
fn finalize_source_delete_paused(
    entry: &PendingSourceDelete,
    pause: impl FnOnce(),
) -> io::Result<()> {
    finalize_source_delete_inner(entry, pause)
}

fn finalize_source_delete_inner(
    entry: &PendingSourceDelete,
    pause: impl FnOnce(),
) -> io::Result<()> {
    let expected_dest_identity = entry
        .dest_identity
        .ok_or_else(|| io::Error::other("destination file identity unavailable"))?;
    let expected_source_identity = entry
        .source_identity
        .ok_or_else(|| io::Error::other("source file identity unavailable"))?;

    // Hold the destination without write or delete sharing until after the source is gone.
    let mut destination = open_destination_for_delete_check(&entry.destination)?;
    let dest_identity = FileIdentity::of(&destination)
        .map_err(|_| io::Error::other("destination file identity unavailable"))?;
    if dest_identity != expected_dest_identity {
        return Err(io::Error::other("destination file was replaced"));
    }

    // The original, held from the check until the removal without write or delete sharing.
    let mut source = match open_source_for_delete(&entry.source) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let source_identity = FileIdentity::of(&source)
        .map_err(|_| io::Error::other("source file identity unavailable"))?;
    if source.metadata()?.len() != entry.source_size || source_identity != expected_source_identity
    {
        return Err(io::Error::other("source file changed after import"));
    }

    // The library must hold what the original held: one file under two names, or a copy of it.
    if entry.was_hardlinked {
        if expected_dest_identity != source_identity {
            return Err(io::Error::other("source and destination contents differ"));
        }
    } else if !same_contents(&mut source, &mut destination)? {
        return Err(io::Error::other("source and destination contents differ"));
    }
    pause();
    // Deleted by its own handle while `destination` stays held: no other file can take its place.
    delete_through(&source, &entry.source)
}

/// Safely removes a staged destination file when an unfinished import is explicitly cancelled.
/// Never deletes a file whose owner cannot be confirmed: `source` must still exist with its
/// recorded identity and size, and `destination` must still match `dest_identity`.
pub fn rollback_staged_destination(entry: &PendingSourceDelete) -> io::Result<()> {
    let expected_dest_identity = entry
        .dest_identity
        .ok_or_else(|| io::Error::other("destination file identity unavailable"))?;
    let expected_source_identity = entry
        .source_identity
        .ok_or_else(|| io::Error::other("source file identity unavailable"))?;

    // Hold the original without write or delete sharing so it stays intact while removing our copy.
    let mut source = open_destination_for_delete_check(&entry.source)?;
    let source_identity = FileIdentity::of(&source)
        .map_err(|_| io::Error::other("source file identity unavailable"))?;
    if source.metadata()?.len() != entry.source_size || source_identity != expected_source_identity
    {
        return Err(io::Error::other("source file changed after import"));
    }

    let mut destination = match open_source_for_delete(&entry.destination) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let dest_identity = FileIdentity::of(&destination)
        .map_err(|_| io::Error::other("destination file identity unavailable"))?;
    if dest_identity != expected_dest_identity {
        return Err(io::Error::other("destination file was replaced"));
    }

    if entry.was_hardlinked {
        if expected_dest_identity != source_identity {
            return Err(io::Error::other("source and destination contents differ"));
        }
    } else if !same_contents(&mut source, &mut destination)? {
        return Err(io::Error::other("source and destination contents differ"));
    }
    delete_through(&destination, &entry.destination)
}

/// Deletes the file an open handle is on.
#[cfg(windows)]
fn delete_through(file: &File, _: &Path) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        SetFileInformationByHandle, FILE_DISPOSITION_INFO, FILE_INFO_BY_HANDLE_CLASS,
    };

    // `FileDispositionInfo` of `FILE_INFO_BY_HANDLE_CLASS`.
    const FILE_DISPOSITION_INFO_CLASS: FILE_INFO_BY_HANDLE_CLASS = FILE_INFO_BY_HANDLE_CLASS(4);
    let information = FILE_DISPOSITION_INFO {
        DeleteFile: true.into(),
    };
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FILE_DISPOSITION_INFO_CLASS,
            &information as *const _ as *const _,
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    }
    .map_err(io::Error::other)
}

/// Deletes the file by its path.
#[cfg(not(windows))]
fn delete_through(_: &File, path: &Path) -> io::Result<()> {
    fs::remove_file(path)
}

/// [`import_sounds`] and the soundboard that receives the sounds, the way `addSounds` adds them:
/// the files are moved first, so that the sounds only get added once their files were moved, and
/// a sound that made it is appended at the end of the soundboard.
///
/// When not a single file could be moved, the soundboard is left as it was and the error lists
/// every failed file: nothing else has changed, and a soundboard asked for on demand is not
/// created before this succeeds.
pub fn add_sounds(
    soundboard: &mut SoundboardData,
    sounds: Vec<SoundData>,
    r#move: bool,
    destination_dir: &Path,
) -> Result<ImportResult, CoreError> {
    add_sounds_on(soundboard, sounds, r#move, destination_dir, &Disk::real())
}

fn add_sounds_on(
    soundboard: &mut SoundboardData,
    sounds: Vec<SoundData>,
    r#move: bool,
    destination_dir: &Path,
    disk: &Disk<'_>,
) -> Result<ImportResult, CoreError> {
    let result = import(sounds, destination_dir, r#move, disk);
    // Nothing could be imported: the caller learns why, and nothing else has changed.
    if let Some(error) = result.all_failed_error() {
        return Err(error);
    }
    soundboard
        .children
        .extend(result.imported.iter().cloned().map(PlayableNode::Sound));
    Ok(result)
}

/// What an import asks of the file system beyond plain reads and writes: the link that puts a
/// file under a new name, and the check for a free name. Tests stand in for a move across
/// devices, or for a check that misses a file.
struct Disk<'a> {
    link: &'a dyn Fn(&Path, &Path) -> io::Result<()>,
    is_free: &'a dyn Fn(&Path) -> bool,
}

impl Disk<'static> {
    /// The file system as it is: a hard link, and a name is free when nothing is there.
    fn real() -> Self {
        Self {
            link: &hard_link,
            is_free: &not_exists,
        }
    }
}

fn hard_link(original: &Path, link: &Path) -> io::Result<()> {
    fs::hard_link(original, link)
}

fn not_exists(path: &Path) -> bool {
    !path.exists()
}

fn import(
    sounds: Vec<SoundData>,
    destination_dir: &Path,
    r#move: bool,
    disk: &Disk<'_>,
) -> ImportResult {
    let mut result = ImportResult::default();
    for mut sound in sounds {
        // Synthetic entries without a path must not break the valid part of an import.
        if sound.path.as_os_str().is_empty() {
            continue;
        }
        if r#move {
            match move_sound(disk, &sound.path, destination_dir) {
                Ok(path) => sound.path = path,
                Err(error) => {
                    result.failures.push(ImportFailure {
                        name: sound.base.name.clone(),
                        source: sound.path.clone(),
                        reason: error.to_string(),
                    });
                    continue;
                }
            }
        }
        result.imported.push(sound);
    }
    result
}

/// Moves a file into a folder without ever replacing an existing file. The file keeps its name
/// when it is free in the destination, otherwise a counter is appended. Returns the path the
/// file was moved to.
fn move_sound(disk: &Disk<'_>, source: &Path, destination_dir: &Path) -> io::Result<PathBuf> {
    let name = source
        .file_name()
        .ok_or_else(|| io::Error::other(format!("\"{}\" is not a file", source.display())))?;
    // The file already is at its destination, e.g. it was imported again from the sounds location.
    if path_key(source) == path_key(&destination_dir.join(name)) {
        return Ok(source.to_path_buf());
    }

    fs::create_dir_all(destination_dir)?;
    let (destination, ()) = with_free_name(destination_dir, name, disk.is_free, |destination| {
        move_without_replacing(disk, source, destination)
    })?;
    Ok(destination)
}

/// Moves a file to a reserved destination, refusing to replace anything.
fn move_without_replacing(disk: &Disk<'_>, source: &Path, destination: &Path) -> io::Result<()> {
    link_or_copy(disk, source, destination)?;

    // The original goes once its copy is in place.
    if let Err(error) = fs::remove_file(source) {
        // The original cannot be removed (it is locked): undo the move, so that no
        // unregistered copy is left behind and the import can be repeated later.
        let _ = fs::remove_file(destination);
        return Err(io::Error::new(
            error.kind(),
            format!("The original file could not be removed: {error}"),
        ));
    }
    Ok(())
}

/// Puts the file at `destination`, which must not exist yet: a hard link, or a copy where a
/// link is not possible. Tells which of the two it is.
fn link_or_copy(disk: &Disk<'_>, source: &Path, destination: &Path) -> io::Result<bool> {
    // A hard link is the same-volume equivalent of rename, but unlike rename it fails
    // instead of replacing an existing file.
    match (disk.link)(source, destination) {
        Ok(()) => return Ok(true),
        // The name was taken in the meantime by another program: the caller tries the next one.
        Err(error) if error.kind() == ErrorKind::AlreadyExists => return Err(error),
        // A hard link cannot cross devices (EXDEV) and some file systems do not support it:
        // copy exclusively instead; the original goes after that, by the caller.
        Err(_) => {}
    }
    copy_exclusive(source, destination)?;
    Ok(false)
}

/// Copies the file to a path that must not exist yet (`create_new`), so that nothing is
/// replaced whatever happened since the name was checked.
fn copy_exclusive(source: &Path, destination: &Path) -> io::Result<()> {
    let mut input = File::open(source)?;
    let modified = input.metadata()?.modified().ok();
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    let written = io::copy(&mut input, &mut output).and_then(|_| output.sync_all());
    drop(output);
    if let Err(error) = written {
        // A half-written copy would pass for the file later on.
        let _ = fs::remove_file(destination);
        return Err(error);
    }
    // The copy takes over the date of the original, as a move keeps it; the date is not what
    // the sound is imported for, so this is tried and not enforced.
    if let Some(modified) = modified {
        if let Ok(file) = File::options().write(true).open(destination) {
            let _ = file.set_modified(modified);
        }
    }
    Ok(())
}

/// Creates a file in `dir` through `place`, under a name that is free: its own, else
/// `name (1).ext`, and so on. `place` gets the path reserved for it; when it fails with
/// [`ErrorKind::AlreadyExists`] the name was taken in the meantime by another program and the
/// next one is tried. Returns the path used and what `place` returned.
fn with_free_name<T>(
    dir: &Path,
    name: &OsStr,
    is_free: &dyn Fn(&Path) -> bool,
    mut place: impl FnMut(&Path) -> io::Result<T>,
) -> io::Result<(PathBuf, T)> {
    let mut attempt = 1;
    loop {
        let reservation = Reservation::acquire(dir, name, attempt, is_free);
        let path = reservation.path.clone();
        let result = place(&path);
        drop(reservation);
        match result {
            Ok(value) => return Ok((path, value)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        if attempt >= MAX_NAME_ATTEMPTS {
            return Err(io::Error::other(format!(
                "No free name could be found for \"{}\" in \"{}\".",
                name.to_string_lossy(),
                dir.display()
            )));
        }
        attempt += 1;
    }
}

/// Writes a new file into `dir` under a free name, its own or `name (1).ext`, never replacing
/// anything: `write` gets the path reserved for it and creates the file itself, exclusively.
pub(crate) fn create_without_replacing<T>(
    dir: &Path,
    name: &OsStr,
    write: impl FnMut(&Path) -> io::Result<T>,
) -> Result<(PathBuf, T), CoreError> {
    Ok(with_free_name(dir, name, &not_exists, write)?)
}

/// A name in a folder held by one import: the imports running in parallel skip it, so they
/// never pick the same name.
struct Reservation {
    key: PathBuf,
    path: PathBuf,
}

impl Reservation {
    /// Reserves a free name for a file: its own name, then `name (n).ext`, starting at the
    /// attempt-th candidate. Names held by imports running in parallel and names already present
    /// on disk are skipped.
    fn acquire(dir: &Path, name: &OsStr, attempt: usize, is_free: &dyn Fn(&Path) -> bool) -> Self {
        let (stem, extension) = split_name(name);
        let mut counter = attempt;
        loop {
            let file_name = if counter == 1 {
                name.to_owned()
            } else {
                format!("{stem} ({}){extension}", counter - 1).into()
            };
            let path = dir.join(&file_name);
            let key = path_key(&path);
            // Taken before the disk check: a parallel import that reaches the same name in the
            // meantime finds it reserved.
            if !reserved().insert(key.clone()) {
                counter += 1;
                continue;
            }
            if is_free(&path) {
                return Self { key, path };
            }
            reserved().remove(&key);
            counter += 1;
        }
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        reserved().remove(&self.key);
    }
}

fn reserved() -> std::sync::MutexGuard<'static, HashSet<PathBuf>> {
    RESERVED
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// The name the way `path.parse` splits it: the stem, and the extension with its dot.
fn split_name(name: &OsStr) -> (String, String) {
    let path = Path::new(name);
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = path
        .extension()
        .map(|extension| format!(".{}", extension.to_string_lossy()))
        .unwrap_or_default();
    (stem, extension)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use ms_core::models::BaseData;

    use super::*;
    use crate::{storage::new_soundboard, test_support::list_dir};

    /// An import environment of its own: a sounds location that does not exist yet, a
    /// soundboard, and a writer for source files.
    struct ImportEnv {
        dir: tempfile::TempDir,
        sounds: PathBuf,
        board: SoundboardData,
    }

    fn make_import_env() -> ImportEnv {
        let dir = tempfile::tempdir().unwrap();
        let sounds = dir.path().join("sounds");
        let board = new_soundboard("Board");
        ImportEnv { dir, sounds, board }
    }

    /// Writes a source file below the environment and returns its path.
    fn write(env: &ImportEnv, relative: &str, content: &str) -> PathBuf {
        let path = env.dir.path().join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    /// The data the renderer sends for a file: the name it shows, and the path of the file.
    fn sound_data(name: &str, file: &Path) -> SoundData {
        SoundData {
            base: BaseData {
                uuid: format!("S-{name}"),
                name: name.to_owned(),
                volume: 1.0,
                keys: Vec::new(),
            },
            path: file.to_path_buf(),
        }
    }

    /// The imported sound with the specified name.
    fn imported<'a>(board: &'a SoundboardData, name: &str) -> &'a SoundData {
        board
            .children
            .iter()
            .find_map(|child| match child {
                PlayableNode::Sound(sound) if sound.base.name == name => Some(sound),
                _ => None,
            })
            .unwrap_or_else(|| panic!("sound \"{name}\" was not imported"))
    }

    fn names(board: &SoundboardData) -> Vec<&str> {
        board
            .children
            .iter()
            .map(|child| child.base().name.as_str())
            .collect()
    }

    /// Across devices: the hard link fails with EXDEV, and the name check misses the file
    /// that is already there.
    fn across_devices() -> Disk<'static> {
        Disk {
            link: &link_across_devices,
            is_free: &always_free,
        }
    }

    /// A file system without hard links (FAT, exFAT): the link is refused.
    fn without_hard_links() -> Disk<'static> {
        Disk {
            link: &refuse_link,
            is_free: &not_exists,
        }
    }

    /// The real file system, except that every name shows as free.
    fn blind_name_check() -> Disk<'static> {
        Disk {
            link: &hard_link,
            is_free: &always_free,
        }
    }

    fn link_across_devices(_: &Path, _: &Path) -> io::Result<()> {
        Err(io::Error::from(ErrorKind::CrossesDevices))
    }

    fn refuse_link(_: &Path, _: &Path) -> io::Result<()> {
        Err(io::Error::from(ErrorKind::PermissionDenied))
    }

    fn always_free(_: &Path) -> bool {
        true
    }

    /// The fork's on-demand soundboard, built the way a caller of this crate builds it: the
    /// soundboard is created only once the files were moved.
    fn import_into_new_soundboard(
        env: &ImportEnv,
        sounds: Vec<SoundData>,
    ) -> Result<SoundboardData, CoreError> {
        let result = import_sounds(sounds, &env.sounds, true);
        if let Some(error) = result.all_failed_error() {
            return Err(error);
        }
        let mut board = new_soundboard("Quick Sounds");
        board
            .children
            .extend(result.imported.into_iter().map(PlayableNode::Sound));
        Ok(board)
    }

    // --- 1. Overwrite protection ---

    #[test]
    fn two_different_sound_mp3_join_a_folder_that_already_holds_a_third() {
        let env = make_import_env();
        fs::create_dir_all(&env.sounds).unwrap();
        write(&env, "sounds/sound.mp3", "third");
        let first = write(&env, "source-a/sound.mp3", "first");
        let second = write(&env, "source-b/sound.mp3", "second");
        let storage = crate::storage::Storage::new(env.dir.path());
        let mut board = env.board.clone();

        let result = add_sounds(
            &mut board,
            vec![sound_data("first", &first), sound_data("second", &second)],
            true,
            &env.sounds,
        )
        .unwrap();

        assert_eq!(
            list_dir(&env.sounds),
            ["sound (1).mp3", "sound (2).mp3", "sound.mp3"]
        );
        assert_eq!(
            read(&env.sounds.join("sound.mp3")),
            "third",
            "the existing file must keep its content"
        );
        // Which of the two moves gets "(1)" is not specified: each record must point at its own file.
        assert_eq!(read(&imported(&board, "first").path), "first");
        assert_eq!(read(&imported(&board, "second").path), "second");
        assert_ne!(
            imported(&board, "first").path,
            imported(&board, "second").path
        );
        assert!(
            !first.exists() && !second.exists(),
            "the sources were moved away"
        );
        assert!(result.failures.is_empty(), "nothing failed");

        // After a restart the records still reference the right files.
        storage.save_soundboards(&[board.clone()]).unwrap();
        let restarted = &storage.load_soundboards().unwrap().soundboards[0];
        assert_eq!(read(&imported(restarted, "first").path), "first");
        assert_eq!(read(&imported(restarted, "second").path), "second");
        assert_eq!(read(&env.sounds.join("sound.mp3")), "third");
    }

    #[test]
    fn an_existing_file_is_never_replaced_even_when_it_appears_after_the_free_name_check() {
        let env = make_import_env();
        fs::create_dir_all(&env.sounds).unwrap();
        write(&env, "sounds/clip.mp3", "another program wrote this");
        let source = write(&env, "source/clip.mp3", "the imported sound");

        // The name shows as free when it is checked (taken in between by another program).
        let result = import(
            vec![sound_data("clip", &source)],
            &env.sounds,
            true,
            &blind_name_check(),
        );

        let [sound] = result.imported.as_slice() else {
            unreachable!("one sound was imported");
        };
        assert_eq!(
            read(&env.sounds.join("clip.mp3")),
            "another program wrote this"
        );
        assert_eq!(read(&sound.path), "the imported sound");
        assert_eq!(sound.path.file_name(), Some(OsStr::new("clip (1).mp3")));
        assert!(!source.exists(), "the source was moved away");
    }

    #[test]
    fn across_devices_the_copy_fallback_moves_the_file_and_keeps_the_protection() {
        let env = make_import_env();
        fs::create_dir_all(&env.sounds).unwrap();
        write(&env, "sounds/clip.mp3", "another program wrote this");
        let source = write(&env, "source/clip.mp3", "the imported sound");

        // A hard link across devices fails with EXDEV; the name check misses the file that is there.
        let result = import(
            vec![sound_data("clip", &source)],
            &env.sounds,
            true,
            &across_devices(),
        );

        let [sound] = result.imported.as_slice() else {
            unreachable!("one sound was imported");
        };
        assert_eq!(
            sound.path.file_name(),
            Some(OsStr::new("clip (1).mp3")),
            "the copy refuses to replace the existing file"
        );
        assert_eq!(read(&sound.path), "the imported sound");
        assert_eq!(
            hard_links_of(&sound.path),
            Some(1),
            "a plain copy, not a link"
        );
        assert_eq!(
            read(&env.sounds.join("clip.mp3")),
            "another program wrote this"
        );
        assert!(!source.exists(), "the original was deleted after the copy");
    }

    #[test]
    fn a_file_system_without_hard_links_falls_back_to_copying() {
        let env = make_import_env();
        let source = write(&env, "source/clip.mp3", "the imported sound");

        let result = import(
            vec![sound_data("clip", &source)],
            &env.sounds,
            true,
            &without_hard_links(),
        );

        let [sound] = result.imported.as_slice() else {
            unreachable!("one sound was imported");
        };
        assert_eq!(read(&sound.path), "the imported sound");
        assert_eq!(
            sound.path.file_name(),
            Some(OsStr::new("clip.mp3")),
            "a free name is kept as is"
        );
        assert!(!source.exists(), "the source was moved away");
    }

    #[test]
    fn a_copied_file_takes_over_the_modification_date_of_the_original() {
        let env = make_import_env();
        let source = write(&env, "source/clip.mp3", "the imported sound");
        // A date far in the past, so that it cannot be mistaken for the time of the copy.
        let past = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        File::options()
            .write(true)
            .open(&source)
            .unwrap()
            .set_modified(past)
            .unwrap();

        import(
            vec![sound_data("clip", &source)],
            &env.sounds,
            true,
            &without_hard_links(),
        );

        let copied = fs::metadata(env.sounds.join("clip.mp3"))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(copied, past);
    }

    /// A real move across volumes, on a machine that has two of them (the temp folder on one
    /// disk, the build folder on another): the hard link fails with EXDEV and the copy fallback
    /// moves the file. Where the two are the same volume there is nothing to see.
    #[test]
    fn across_volumes_a_real_move_is_a_copy() {
        let env = make_import_env();
        let source = write(&env, "source/clip.mp3", "the imported sound");
        let Ok(build_dir) = build_folder() else {
            return;
        };
        let other_volume = build_dir.join(format!("ms-library-exdev-{}", std::process::id()));
        let _ = fs::remove_dir_all(&other_volume);
        fs::create_dir_all(&other_volume).unwrap();

        // Whether a hard link spans the two: when it does, the test has nothing to check.
        let probe = other_volume.join("probe.bin");
        match fs::hard_link(&source, &probe) {
            Err(error) if error.kind() == ErrorKind::CrossesDevices => {}
            _ => {
                let _ = fs::remove_dir_all(&other_volume);
                return;
            }
        }

        let result = import_sounds(vec![sound_data("clip", &source)], &other_volume, true);

        let [sound] = result.imported.as_slice() else {
            unreachable!("one sound was imported: {:?}", result.failures);
        };
        assert_eq!(read(&sound.path), "the imported sound");
        assert_eq!(
            hard_links_of(&sound.path),
            Some(1),
            "a plain copy, not a link"
        );
        assert!(!source.exists(), "the original was deleted after the copy");
        let _ = fs::remove_dir_all(&other_volume);
    }

    /// `target/debug`, where the test binary runs from; `Err` when it cannot be told.
    fn build_folder() -> io::Result<PathBuf> {
        let executable = std::env::current_exe()?;
        Ok(executable
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| io::Error::other("no build folder"))?
            .to_path_buf())
    }

    /// How many names the file has on its volume: 1 for a plain copy.
    #[cfg(windows)]
    fn hard_links_of(path: &Path) -> Option<u32> {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let file = File::open(path).ok()?;
        let mut information = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut information) }
            .ok()?;
        Some(information.nNumberOfLinks)
    }

    #[cfg(not(windows))]
    fn hard_links_of(path: &Path) -> Option<u32> {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(path)
            .ok()
            .map(|metadata| metadata.nlink() as u32)
    }

    #[test]
    fn imports_running_in_parallel_never_pick_the_same_name() {
        // Repeated on fresh folders: the race shows now and then, if it is there.
        for round in 0..20 {
            let env = make_import_env();
            let sounds = env.dir.path().join(format!("sounds-{round}"));
            let sources = [
                write(&env, "a/clip.mp3", "a"),
                write(&env, "b/clip.mp3", "b"),
                write(&env, "c/clip.mp3", "c"),
            ];

            // Two imports overlap: one batch of two files and a second one, started while the first runs.
            let (first, second) = std::thread::scope(|scope| {
                let batch = vec![sound_data("a", &sources[0]), sound_data("b", &sources[1])];
                let one = vec![sound_data("c", &sources[2])];
                let first = scope.spawn(|| import_sounds(batch, &sounds, true));
                let second = scope.spawn(|| import_sounds(one, &sounds, true));
                (first.join().unwrap(), second.join().unwrap())
            });

            assert_eq!(
                list_dir(&sounds),
                ["clip (1).mp3", "clip (2).mp3", "clip.mp3"],
                "round {round}"
            );
            let all = first.imported.iter().chain(&second.imported);
            let paths: HashSet<&Path> = all.map(|sound| sound.path.as_path()).collect();
            assert_eq!(paths.len(), 3, "every record has a path of its own");
            for sound in first.imported.iter().chain(&second.imported) {
                assert_eq!(
                    read(&sound.path),
                    sound.base.name,
                    "each record points at its own file"
                );
            }
            assert!(
                first.failures.is_empty() && second.failures.is_empty(),
                "nothing failed"
            );
        }
    }

    #[test]
    fn a_file_that_already_is_in_the_sounds_location_is_imported_in_place() {
        let env = make_import_env();
        let local = write(&env, "sounds/local.mp3", "already here");
        let elsewhere = write(&env, "source/remote.mp3", "comes from outside");
        let mut board = env.board.clone();

        add_sounds(
            &mut board,
            vec![
                sound_data("local", &local),
                sound_data("remote", &elsewhere),
            ],
            true,
            &env.sounds,
        )
        .unwrap();

        assert_eq!(
            imported(&board, "local").path,
            local,
            "the file is neither renamed nor duplicated"
        );
        assert_eq!(
            imported(&board, "remote").path,
            env.sounds.join("remote.mp3")
        );
        assert_eq!(list_dir(&env.sounds), ["local.mp3", "remote.mp3"]);
    }

    #[cfg(windows)]
    #[test]
    fn another_spelling_of_the_sounds_location_is_still_the_same_folder() {
        // Another spelling of the same folder (upper case, trailing separator) is the same location.
        let env = make_import_env();
        let local = write(&env, "sounds/again.mp3", "in place");
        let upper_case = PathBuf::from(format!(
            "{}{}",
            env.sounds.to_string_lossy().to_uppercase(),
            std::path::MAIN_SEPARATOR
        ));

        let result = import(
            vec![sound_data("again", &local)],
            &upper_case,
            true,
            &Disk::real(),
        );

        assert_eq!(
            result.imported[0].path, local,
            "still recognized as its own location"
        );
        assert_eq!(
            list_dir(&env.sounds),
            ["again.mp3"],
            "no counter copy was made"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_locked_source_is_neither_moved_nor_copied() {
        let env = make_import_env();
        let source = write(&env, "source/locked.mp3", "held by another program");
        write(&env, "sounds/present.mp3", "already imported");
        let lock = crate::test_support::hold_without_delete(&source);
        let mut board = env.board.clone();

        let error = add_sounds(
            &mut board,
            vec![sound_data("locked", &source)],
            true,
            &env.sounds,
        )
        .unwrap_err();

        assert!(error.to_string().starts_with("locked: "), "{error}");
        assert_eq!(
            list_dir(&env.sounds),
            ["present.mp3"],
            "nothing is left behind in the sounds location"
        );
        assert_eq!(
            read(&source),
            "held by another program",
            "the original stays where it was"
        );
        assert!(
            board.children.is_empty(),
            "nothing is imported without its file"
        );
        drop(lock);

        // Once the other program is done, the same import goes through.
        add_sounds(
            &mut board,
            vec![sound_data("locked", &source)],
            true,
            &env.sounds,
        )
        .unwrap();
        assert_eq!(
            read(&imported(&board, "locked").path),
            "held by another program"
        );
    }

    // --- 2. Batch import with a file that cannot be moved ---

    #[cfg(windows)]
    #[test]
    fn a_batch_of_a_free_and_a_locked_file_imports_the_free_one_and_reports_the_locked_one() {
        let env = make_import_env();
        let free = write(&env, "source/free.mp3", "free");
        let locked = write(&env, "source/locked.mp3", "locked");
        let storage = crate::storage::Storage::new(env.dir.path());
        let lock = crate::test_support::hold_without_delete(&locked);
        let mut board = env.board.clone();
        let sounds = vec![sound_data("free", &free), sound_data("locked", &locked)];

        // The import does not fail as a whole.
        let result = add_sounds(&mut board, sounds.clone(), true, &env.sounds).unwrap();

        assert_eq!(
            names(&board),
            ["free"],
            "only the movable sound is imported"
        );
        assert_eq!(read(&imported(&board, "free").path), "free");
        assert!(!free.exists(), "the free file was moved");
        assert!(
            locked.exists() && read(&locked) == "locked",
            "the locked file stayed where it was"
        );
        assert_eq!(
            list_dir(&env.sounds),
            ["free.mp3"],
            "no stray copy of the locked file"
        );

        let reports = result.reports();
        assert_eq!(
            reports.len(),
            1,
            "one report per file that could not be moved"
        );
        assert!(
            reports[0].starts_with("locked: "),
            "the report names the sound: {}",
            reports[0]
        );
        assert!(
            reports[0].contains("os error"),
            "the reason is the file system error: {}",
            reports[0]
        );

        // After a restart the soundboard holds the imported sound, pointing at an existing file.
        storage.save_soundboards(&[board.clone()]).unwrap();
        let restarted = &storage.load_soundboards().unwrap().soundboards[0];
        assert_eq!(names(restarted), ["free"]);
        assert_eq!(read(&imported(restarted, "free").path), "free");
        drop(lock);

        // The locked file can be imported afterwards; it lands next to the first one.
        add_sounds(
            &mut board,
            vec![sound_data("locked", &locked)],
            true,
            &env.sounds,
        )
        .unwrap();
        assert_eq!(read(&imported(&board, "locked").path), "locked");
    }

    #[cfg(windows)]
    #[test]
    fn when_every_move_fails_the_import_is_rejected_and_every_file_is_reported() {
        let env = make_import_env();
        let kept = write(&env, "source/kept.mp3", "kept"); // Imported earlier, without moving its file.
        let mut board = env.board.clone();
        add_sounds(
            &mut board,
            vec![sound_data("kept", &kept)],
            false,
            &env.sounds,
        )
        .unwrap();
        let before = board.clone();
        let locked = write(&env, "source/locked.mp3", "locked");
        let missing = env
            .dir
            .path()
            .join("source")
            .join("deleted-in-the-meantime.mp3");
        let lock = crate::test_support::hold_without_delete(&locked);

        let sounds = vec![
            sound_data("locked", &locked),
            sound_data("missing", &missing),
        ];
        // Every file is reported, and the rejection lists them all.
        let result = import_sounds(sounds.clone(), &env.sounds, true);
        let error = add_sounds(&mut board, sounds, true, &env.sounds).unwrap_err();

        let message = error.to_string();
        assert!(
            message.starts_with("locked: ") && message.contains("\nmissing: "),
            "the rejection lists every failed file: {message}"
        );
        assert_eq!(result.failures.len(), 2, "one report per file");
        assert_eq!(result.reports().join("\n"), message);
        assert_eq!(board, before, "no sound is imported without its file");
        assert!(list_dir(&env.sounds).is_empty());
        drop(lock);
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_import_does_not_create_the_soundboard_it_asked_for_on_demand() {
        let env = make_import_env();
        let locked = write(&env, "source/locked.mp3", "locked");
        let lock = crate::test_support::hold_without_delete(&locked);

        assert!(import_into_new_soundboard(&env, vec![sound_data("locked", &locked)]).is_err());
        assert!(
            list_dir(&env.sounds).is_empty(),
            "no empty soundboard is left behind, and no file"
        );
        drop(lock);

        // With a movable file the on-demand soundboard is created and receives the sound.
        let board = import_into_new_soundboard(&env, vec![sound_data("locked", &locked)]).unwrap();
        assert_eq!(names(&board), ["locked"]);
    }

    #[test]
    fn a_source_file_that_vanished_is_reported_without_cancelling_the_rest_of_the_batch() {
        let env = make_import_env();
        let present = write(&env, "source/present.mp3", "present");
        let vanished = env.dir.path().join("source").join("vanished.mp3");
        let mut board = env.board.clone();

        let result = add_sounds(
            &mut board,
            vec![
                sound_data("vanished", &vanished),
                sound_data("present", &present),
            ],
            true,
            &env.sounds,
        )
        .unwrap();

        assert_eq!(names(&board), ["present"]);
        assert_eq!(read(&imported(&board, "present").path), "present");
        let reports = result.reports();
        assert_eq!(reports.len(), 1);
        assert!(
            reports[0].starts_with("vanished: "),
            "the report names the sound: {}",
            reports[0]
        );
    }

    #[test]
    fn an_import_that_does_not_move_files_keeps_the_original_paths() {
        let env = make_import_env();
        let source = write(&env, "source/clip.mp3", "stays");
        let mut board = env.board.clone();

        let result = add_sounds(
            &mut board,
            vec![sound_data("clip", &source)],
            false,
            &env.sounds,
        )
        .unwrap();

        assert_eq!(imported(&board, "clip").path, source);
        assert_eq!(read(&source), "stays");
        assert!(
            !env.sounds.exists(),
            "the sounds location is not even created"
        );
        assert!(result.failures.is_empty());
    }

    #[test]
    fn entries_without_a_path_are_left_out_and_not_reported() {
        let env = make_import_env();
        let source = write(&env, "source/clip.mp3", "stays");
        let synthetic = sound_data("nowhere", Path::new(""));
        let mut board = env.board.clone();

        let result = add_sounds(
            &mut board,
            vec![synthetic.clone(), sound_data("clip", &source)],
            true,
            &env.sounds,
        )
        .unwrap();

        assert_eq!(names(&board), ["clip"]);
        assert!(result.failures.is_empty());
        assert!(import_sounds(vec![synthetic], &env.sounds, false)
            .imported
            .is_empty());
    }

    #[test]
    fn without_a_sounds_location_in_the_settings_imports_go_to_the_default_folder() {
        let dir = tempfile::tempdir().unwrap();
        let storage = crate::storage::Storage::new(dir.path());
        let settings = ms_core::models::SettingsData::default();
        let source = dir.path().join("source").join("clip.mp3");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "clip").unwrap();

        import_sounds(
            vec![sound_data("clip", &source)],
            &storage.sounds_location(&settings),
            true,
        );

        // `<app data>/MegaSoundboard/Sounds`, the folder the fork falls back to.
        let default = dir.path().join("MegaSoundboard").join("Sounds");
        assert_eq!(storage.default_sounds_dir(), default);
        assert_eq!(read(&default.join("clip.mp3")), "clip");
        assert!(!source.exists());
    }

    #[test]
    fn a_failure_reads_as_the_reason_of_its_sound() {
        assert!(ImportResult::default().all_failed_error().is_none());

        let failure = ImportFailure {
            name: "a".to_owned(),
            source: PathBuf::from("a.mp3"),
            reason: "locked".to_owned(),
        };
        let mut result = ImportResult::default();
        result.failures.push(failure.clone());
        assert_eq!(failure.to_string(), "a: locked");
        assert_eq!(result.reports(), ["a: locked"]);
        assert_eq!(
            result.all_failed_error().map(|error| error.to_string()),
            Some("a: locked".to_owned())
        );

        // A batch of which the other files made it is no failure of the import.
        result.imported.push(sound_data("b", Path::new("b.mp3")));
        assert!(result.all_failed_error().is_none());
    }

    #[cfg(windows)]
    #[test]
    fn p1_external_delete_at_pause_cannot_lose_last_copy() {
        let env = make_import_env();
        let source = write(&env, "source/race.mp3", "race bytes");
        let staged = stage_sounds(vec![sound_data("race", &source)], &env.sounds, true);
        assert_eq!(staged.pending_deletes.len(), 1);
        let entry = &staged.pending_deletes[0];
        assert!(entry.was_hardlinked);

        let dest = entry.destination.clone();
        let mut external_remove = None;
        let mut external_replace = None;
        let outcome = finalize_source_delete_paused(entry, || {
            external_remove = Some(fs::remove_file(&dest));
            external_replace = Some(fs::write(&dest, b"replaced"));
        });

        assert!(
            entry.source.is_file() || entry.destination.is_file(),
            "lost both source and destination! outcome={outcome:?}"
        );
        if entry.destination.is_file() {
            assert!(external_remove.unwrap().is_err());
            assert!(external_replace.unwrap().is_err());
            assert_eq!(fs::read(&entry.destination).unwrap(), b"race bytes");
        } else {
            assert!(outcome.is_err(), "deleted source when destination was gone");
            assert_eq!(fs::read(&entry.source).unwrap(), b"race bytes");
        }
    }

    #[cfg(windows)]
    #[test]
    fn p1_external_delete_at_pause_copy_cannot_lose_last_copy() {
        let env = make_import_env();
        let source = write(&env, "source/race_copy.mp3", "copy bytes");
        let staged = stage_sounds(vec![sound_data("race_copy", &source)], &env.sounds, true);
        let mut entry = staged.pending_deletes[0].clone();

        // Turn the staged hardlink into an independent copy, as across volumes.
        fs::remove_file(&entry.destination).unwrap();
        fs::write(&entry.destination, b"copy bytes").unwrap();
        entry.was_hardlinked = false;
        entry.dest_identity = FileIdentity::of(&File::open(&entry.destination).unwrap()).ok();

        let dest = entry.destination.clone();
        let src = entry.source.clone();
        let mut external_remove = None;
        let mut external_write_src = None;
        let outcome = finalize_source_delete_paused(&entry, || {
            external_remove = Some(fs::remove_file(&dest));
            external_write_src = Some(OpenOptions::new().write(true).open(&src));
        });

        assert!(outcome.is_ok(), "{outcome:?}");
        assert!(
            external_remove.unwrap().is_err(),
            "destination was protected"
        );
        assert!(
            external_write_src.unwrap().is_err(),
            "source could not be written during comparison"
        );
        assert!(!entry.source.exists());
        assert_eq!(fs::read(&entry.destination).unwrap(), b"copy bytes");
    }

    #[cfg(windows)]
    #[test]
    fn p1_source_open_for_write_keeps_source_and_reports_error() {
        let env = make_import_env();
        let source = write(&env, "source/writing.mp3", "original bytes");
        let staged = stage_sounds(vec![sound_data("writing", &source)], &env.sounds, true);
        let mut entry = staged.pending_deletes[0].clone();
        fs::remove_file(&entry.destination).unwrap();
        fs::write(&entry.destination, b"original bytes").unwrap();
        entry.was_hardlinked = false;
        entry.dest_identity = FileIdentity::of(&File::open(&entry.destination).unwrap()).ok();

        let writer = OpenOptions::new().write(true).open(&entry.source).unwrap();
        let outcome = finalize_source_delete(&entry);
        drop(writer);

        assert!(outcome.is_err(), "open writer must block cleanup");
        assert_eq!(fs::read(&entry.source).unwrap(), b"original bytes");
        assert_eq!(fs::read(&entry.destination).unwrap(), b"original bytes");
    }

    #[test]
    fn p1_missing_identity_never_treats_none_as_equal() {
        let env = make_import_env();
        let source = write(&env, "source/noid.mp3", "bytes");
        let staged = stage_sounds(vec![sound_data("noid", &source)], &env.sounds, true);
        let mut entry = staged.pending_deletes[0].clone();
        entry.source_identity = None;
        assert!(finalize_source_delete(&entry).is_err());
        assert!(entry.source.is_file());

        let mut entry2 = staged.pending_deletes[0].clone();
        entry2.dest_identity = None;
        assert!(finalize_source_delete(&entry2).is_err());
        assert!(entry2.source.is_file());
    }
}
