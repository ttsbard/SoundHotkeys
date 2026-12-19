//! Watching the folder a soundboard is linked to, so that its sounds follow the files without
//! polling on a timer.
//!
//! [`FolderWatcher`] reports what changed among the audio files directly inside the folder,
//! once the file system has settled; [`sync_linked_folder`] brings a soundboard in line with
//! the folder, the way `Soundboard.syncSounds` does. Used together, an application keeps a
//! linked soundboard current:
//!
//! ```no_run
//! use std::sync::{Arc, Mutex};
//! use ms_core::models::SoundboardData;
//! use ms_library::watcher::{DEBOUNCE, FolderWatcher, sync_linked_folder};
//!
//! # let soundboard: Arc<Mutex<SoundboardData>> = unimplemented!();
//! # let folder = std::path::Path::new(r"D:\Sounds");
//! # let mut soundboard_for_watching = Arc::clone(&soundboard);
//! let watcher = FolderWatcher::start(folder, DEBOUNCE, move |_| {
//!     // One batch is one sync: what was added comes, what was removed goes.
//!     if sync_linked_folder(&mut soundboard_for_watching.lock().unwrap()) {
//!         // …save the soundboards and tell the interface.
//!     }
//! })?;
//! # let _ = watcher;
//! # Ok::<(), ms_core::ports::CoreError>(())
//! ```
//!
//! `notify` 8.2 has no debounce of its own, so the settling is done here.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{
        mpsc::{self, Receiver, RecvTimeoutError},
        Mutex, PoisonError,
    },
    time::Duration,
};

use ms_core::{
    models::{BaseData, PlayableNode, SoundData, SoundboardData},
    ports::CoreError,
};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};

use crate::paths::{is_valid_sound_file, path_key};

/// How long the watcher waits for the file system to go quiet before it reports a change.
pub const DEBOUNCE: Duration = Duration::from_millis(100);

// =====================================================================================
// Keeping a soundboard in line with its folder
// =====================================================================================

/// Brings a soundboard in line with its linked folder (`Soundboard.syncSounds`): an audio file
/// in the folder that no direct sound of the soundboard points at gets a sound at the end, and
/// a direct sound whose file is gone is removed. Groups, and the sounds inside them, are left
/// alone. Returns whether anything changed.
///
/// Without a linked folder nothing changes. Neither does a soundboard whose folder cannot be
/// read in full (it was removed, its drive is not there, or the reading breaks off part-way):
/// a partial reading is no proof that its sounds are gone, so they are left as they are, and a
/// warning is logged.
pub fn sync_linked_folder(soundboard: &mut SoundboardData) -> bool {
    let Some(folder) = soundboard.linked_folder.as_deref() else {
        return false;
    };
    // The folder with the separators of the platform, as `path.join` leaves every path it makes.
    let folder: PathBuf = folder.components().collect();
    sync_with_reading(soundboard, &folder, audio_files(&folder))
}

/// Brings the soundboard in line with a reading of its folder; `Err` stands for a folder that
/// cannot be read in full, and leaves the soundboard as it is, for what a reading that broke
/// off got to is no proof that the files after the break are gone.
fn sync_with_reading(
    soundboard: &mut SoundboardData,
    folder: &Path,
    reading: Result<Vec<PathBuf>, String>,
) -> bool {
    let files = match reading {
        Ok(files) => files,
        Err(reason) => {
            log::warn!(
                "The linked folder {} cannot be read in full ({reason}); its soundboard keeps its sounds",
                folder.display()
            );
            return false;
        }
    };
    let mut changed = add_synced_sounds(soundboard, &files);
    changed |= remove_synced_sounds(soundboard, &files);
    changed
}

/// The audio files directly inside the folder, by path, or the reason the reading cannot stand
/// for the whole folder: one that cannot be opened, an entry that cannot be read, or an entry
/// whose file type cannot be told. The files after such a break would be taken for gone.
fn audio_files(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) => return Err(format!("the folder cannot be opened: {error}")),
    };
    audio_files_of(entries)
}

/// The audio files of one reading, on the same terms as [`audio_files`]. The entries come from
/// outside, so that a test can break the reading off where it pleases.
fn audio_files_of<E, I>(entries: I) -> Result<Vec<PathBuf>, String>
where
    E: EntryInfo,
    I: IntoIterator<Item = std::io::Result<E>>,
{
    let mut files = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => return Err(format!("an entry cannot be read: {error}")),
        };
        let is_file = match entry.is_file() {
            Ok(is_file) => is_file,
            Err(error) => {
                return Err(format!(
                    "the file type of {} cannot be told: {error}",
                    entry.path().display()
                ));
            }
        };
        if is_file {
            let path = entry.path();
            if is_valid_sound_file(&path) {
                files.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}

/// What one entry of a directory reading tells, so that a test can stand in for
/// [`std::fs::DirEntry`], which cannot be had by hand.
trait EntryInfo {
    /// The path of the entry, as [`std::fs::DirEntry::path`] gives it.
    fn path(&self) -> PathBuf;

    /// Whether the entry is a file, as [`std::fs::DirEntry::file_type`] tells it; `Err` when
    /// the type cannot be told, as on a drive that goes away mid-reading.
    fn is_file(&self) -> std::io::Result<bool>;
}

impl EntryInfo for std::fs::DirEntry {
    fn path(&self) -> PathBuf {
        self.path()
    }

    fn is_file(&self) -> std::io::Result<bool> {
        self.file_type().map(|kind| kind.is_file())
    }
}

fn add_synced_sounds(soundboard: &mut SoundboardData, files: &[PathBuf]) -> bool {
    let mut changed = false;
    for file in files {
        if soundboard.children.iter().any(
            |child| matches!(child, PlayableNode::Sound(sound) if same_file(&sound.path, file)),
        ) {
            continue;
        }
        let name = file
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Appended at the end: the new sound must not land before the last child.
        soundboard.children.push(PlayableNode::Sound(SoundData {
            base: BaseData::new(name),
            path: file.clone(),
        }));
        changed = true;
    }
    changed
}

fn remove_synced_sounds(soundboard: &mut SoundboardData, files: &[PathBuf]) -> bool {
    let before = soundboard.children.len();
    soundboard.children.retain(|child| match child {
        PlayableNode::Group(_) => true,
        PlayableNode::Sound(sound) => files.iter().any(|file| same_file(&sound.path, file)),
    });
    soundboard.children.len() != before
}

/// Whether two paths lead to the same file. On Windows, where names are not told apart by
/// case, a sound keeps its hotkey when its file is only renamed to another case.
fn same_file(a: &Path, b: &Path) -> bool {
    path_key(a) == path_key(b)
}

// =====================================================================================
// The watcher
// =====================================================================================

/// A change among the audio files of a watched folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderChange {
    /// An audio file is there now: it was added, or written again under its name.
    Added(PathBuf),
    /// An audio file is gone: removed, or renamed away.
    Removed(PathBuf),
    /// The watcher could not go on; nothing more is reported for the folder.
    Failed(String),
}

/// Watches a folder and reports, once the file system has settled, what changed among the
/// audio files directly inside it.
///
/// The reports come in batches, each through `on_changes`, on a thread of the watcher's own: a
/// batch is what one burst of activity came to, read off the folder after a while without
/// further events ([`DEBOUNCE`] or the given time). A file that is there is
/// [`FolderChange::Added`], a name of which nothing is left is [`FolderChange::Removed`],
/// whatever the operating system said happened to it. Files that are no sounds, and anything
/// in subfolders, are not reported.
///
/// Watching ends with [`FolderWatcher::stop`] or when the watcher is dropped.
#[derive(Debug)]
pub struct FolderWatcher {
    watcher: Mutex<Option<RecommendedWatcher>>,
}

impl FolderWatcher {
    /// Starts watching the audio files directly inside `folder`. `Err` when the folder cannot
    /// be watched: it is no folder, or the operating system refuses.
    pub fn start(
        folder: impl AsRef<Path>,
        debounce: Duration,
        on_changes: impl Fn(Vec<FolderChange>) + Send + 'static,
    ) -> Result<Self, CoreError> {
        let folder = std::path::absolute(folder.as_ref())?;
        if !folder.is_dir() {
            return Err(CoreError::NotFound(format!(
                "{} is not a folder",
                folder.display()
            )));
        }

        let (sender, receiver) = mpsc::channel::<Seen>();
        let watched = folder.clone();
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<Event>| match event {
                Ok(event) => {
                    for path in event.paths {
                        // Only the audio files directly inside the folder count.
                        if path.parent() == Some(watched.as_path()) && is_valid_sound_file(&path) {
                            let _ = sender.send(Seen::Mentioned(path));
                        }
                    }
                }
                Err(error) => {
                    let _ = sender.send(Seen::Failed(error.to_string()));
                }
            })
            .map_err(|error| CoreError::from(error.to_string()))?;
        watcher
            .watch(&folder, RecursiveMode::NonRecursive)
            .map_err(|error| CoreError::from(error.to_string()))?;

        std::thread::Builder::new()
            .name("folder-watcher".to_owned())
            .spawn(move || report(receiver, debounce, &on_changes))?;
        Ok(Self {
            watcher: Mutex::new(Some(watcher)),
        })
    }

    /// Stops watching. A report already on its way may still come.
    pub fn stop(&self) {
        self.watcher
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
    }
}

impl Drop for FolderWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

/// What the operating system told the watcher, before the folder had its say.
enum Seen {
    Mentioned(PathBuf),
    Failed(String),
}

/// Forwards what the watcher saw, once the folder went quiet after it.
fn report(receiver: Receiver<Seen>, debounce: Duration, on_changes: &dyn Fn(Vec<FolderChange>)) {
    let mut mentioned = BTreeSet::new();
    let mut failures = Vec::new();
    loop {
        // The first event of a burst; when the watcher is gone the channel closes.
        match receiver.recv() {
            Ok(seen) => collect(seen, &mut mentioned, &mut failures),
            Err(_) => return,
        }
        // What follows belongs to the same burst, until the folder has been quiet for a while.
        let disconnected = loop {
            match receiver.recv_timeout(debounce) {
                Ok(seen) => collect(seen, &mut mentioned, &mut failures),
                Err(RecvTimeoutError::Timeout) => break false,
                // The watcher was stopped with a burst on its way: it is reported all the same.
                Err(RecvTimeoutError::Disconnected) => break true,
            }
        };

        // The folder as it is now tells what became of each name, as the fork's watcher does.
        let changes: Vec<FolderChange> = mentioned
            .iter()
            .filter_map(|path| {
                if path.is_file() {
                    Some(FolderChange::Added(path.clone()))
                } else if path.exists() {
                    // A folder that happens to be named like a sound is nothing to report.
                    None
                } else {
                    Some(FolderChange::Removed(path.clone()))
                }
            })
            .chain(failures.drain(..).map(FolderChange::Failed))
            .collect();
        // A burst can come to nothing, as when a folder named like a sound appears.
        if !changes.is_empty() {
            on_changes(changes);
        }
        mentioned.clear();
        if disconnected {
            return;
        }
    }
}

fn collect(seen: Seen, mentioned: &mut BTreeSet<PathBuf>, failures: &mut Vec<String>) {
    match seen {
        Seen::Mentioned(path) => {
            mentioned.insert(path);
        }
        Seen::Failed(reason) => failures.push(reason),
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, io, sync::Arc, time::Instant};

    use ms_core::models::{GroupBusyPolicy, GroupData, GroupMode};

    use super::*;

    const SETTLE: Duration = Duration::from_millis(40);

    fn tempdir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    /// Waits until `condition` holds; `false` when it does not within a few seconds.
    fn wait_until(mut condition: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !condition() {
            if Instant::now() > deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }

    /// Whether `condition` stays false for a short while.
    fn stays_false_for(mut condition: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_millis(400);
        while Instant::now() < deadline {
            if condition() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        !condition()
    }

    fn names(soundboard: &SoundboardData) -> Vec<&str> {
        soundboard
            .children
            .iter()
            .map(|child| child.base().name.as_str())
            .collect()
    }

    fn names_in_group(node: &PlayableNode) -> Vec<&str> {
        let PlayableNode::Group(group) = node else {
            panic!("a group");
        };
        group
            .children
            .iter()
            .map(|child| child.base().name.as_str())
            .collect()
    }

    fn linked_board(folder: &Path) -> SoundboardData {
        let mut soundboard = crate::storage::new_soundboard("Linked");
        soundboard.linked_folder = Some(folder.to_path_buf());
        soundboard
    }

    fn sound_named(name: &str, path: &Path) -> PlayableNode {
        PlayableNode::Sound(SoundData {
            base: BaseData::new(name),
            path: path.to_path_buf(),
        })
    }

    fn group_with(sound: PlayableNode) -> PlayableNode {
        PlayableNode::Group(GroupData {
            base: BaseData::new("Group"),
            children: vec![sound],
            mode: GroupMode::First,
            busy_policy: GroupBusyPolicy::App,
            progress: None,
        })
    }

    fn sound_path(node: &PlayableNode) -> &Path {
        let PlayableNode::Sound(sound) = node else {
            panic!("a sound");
        };
        &sound.path
    }

    // --- is_valid_sound_file ---

    #[test]
    fn the_audio_files_a_linked_folder_mirrors() {
        for file in [
            "a.mp3",
            "a.wav",
            "a.ogg",
            "a.MP3",
            "b.Wav",
            "c.OGG",
            "Airhorn.Mp3",
            "dir.with.dots/a.mp3",
            "archive.tar.wav",
        ] {
            assert!(is_valid_sound_file(Path::new(file)), "{file}");
        }
        for file in [
            "a.txt", "a.TXT", "a.mp4", "a.flac", "a.FLAC", "a", "a.", ".mp3", "mp3",
        ] {
            assert!(!is_valid_sound_file(Path::new(file)), "{file}");
        }
    }

    // --- sync_linked_folder ---

    #[test]
    fn the_audio_files_of_the_folder_become_sounds_at_the_end() {
        let dir = tempdir();
        let folder = dir.path().join("sounds");
        fs::create_dir(&folder).unwrap();
        for file in ["b.wav", "a.mp3", "c.ogg", "notes.txt", "d.mp4"] {
            fs::write(folder.join(file), "x").unwrap();
        }
        fs::create_dir(folder.join("sub.mp3")).unwrap();
        fs::write(folder.join("sub.mp3").join("nested.mp3"), "x").unwrap();
        let mut soundboard = linked_board(&folder);
        soundboard
            .children
            .push(group_with(sound_named("Inside", Path::new("D:/gone.mp3"))));

        assert!(sync_linked_folder(&mut soundboard));

        // The group stays first; a sound comes for every audio file, named after the file and
        // pointing at it, in the order of the folder.
        assert_eq!(names(&soundboard), ["Group", "a", "b", "c"]);
        let [_, a, b, c] = soundboard.children.as_slice() else {
            unreachable!("the soundboard has four children");
        };
        assert_eq!(sound_path(a), folder.join("a.mp3"));
        assert_eq!(sound_path(b), folder.join("b.wav"));
        assert_eq!(sound_path(c), folder.join("c.ogg"));
        let PlayableNode::Sound(a) = a else {
            panic!("a sound");
        };
        assert_eq!(a.base.volume, 1.0);
        assert!(a.base.keys.is_empty());
        assert!(!a.base.uuid.is_empty());

        // Nothing more to do until the folder changes: every sound stays as it is.
        let PlayableNode::Sound(a) = &mut soundboard.children[1] else {
            panic!("a sound");
        };
        a.base.keys = vec![29, 57];
        let before = soundboard.clone();
        assert!(!sync_linked_folder(&mut soundboard));
        assert_eq!(soundboard, before);

        // A file that comes gets a sound at the end; one that goes takes its sound along.
        fs::write(folder.join("e.mp3"), "x").unwrap();
        fs::remove_file(folder.join("b.wav")).unwrap();
        assert!(sync_linked_folder(&mut soundboard));
        assert_eq!(names(&soundboard), ["Group", "a", "c", "e"]);
        let PlayableNode::Sound(a) = &soundboard.children[1] else {
            panic!("a sound");
        };
        assert_eq!(a.base.keys, [29, 57], "the sound kept its hotkey");
    }

    #[test]
    fn files_spelled_in_any_case_are_mirrored() {
        let dir = tempdir();
        let folder = dir.path().join("sounds");
        fs::create_dir(&folder).unwrap();
        for file in [
            "Airhorn.MP3",
            "drum.Wav",
            "crash.OGG",
            "notes.TXT",
            "solo.FLAC",
        ] {
            fs::write(folder.join(file), "x").unwrap();
        }
        let mut soundboard = linked_board(&folder);

        assert!(sync_linked_folder(&mut soundboard));

        // A sound comes for the supported extensions however they are spelled, named after
        // the file and pointing at it; the others stay out.
        assert_eq!(names(&soundboard), ["Airhorn", "crash", "drum"]);
        let [airhorn, crash, drum] = soundboard.children.as_slice() else {
            unreachable!("the soundboard has three children");
        };
        assert_eq!(sound_path(airhorn), folder.join("Airhorn.MP3"));
        assert_eq!(sound_path(crash), folder.join("crash.OGG"));
        assert_eq!(sound_path(drum), folder.join("drum.Wav"));
    }

    #[test]
    fn groups_and_the_sounds_inside_them_are_left_alone() {
        let dir = tempdir();
        let folder = dir.path().join("sounds");
        fs::create_dir(&folder).unwrap();
        let mut soundboard = linked_board(&folder);
        let group = group_with(sound_named("Inside", &folder.join("gone.mp3")));
        let group_uuid = group.uuid().to_owned();
        soundboard.children.push(group);
        soundboard
            .children
            .push(sound_named("Direct", &folder.join("gone-too.mp3")));

        assert!(sync_linked_folder(&mut soundboard));

        // The direct sound whose file is gone goes; the group, and what is in it, stay.
        assert_eq!(names(&soundboard), ["Group"]);
        assert_eq!(soundboard.children[0].uuid(), group_uuid);
        assert_eq!(names_in_group(&soundboard.children[0]), ["Inside"]);
    }

    #[test]
    fn without_a_linked_folder_nothing_changes() {
        let mut soundboard = crate::storage::new_soundboard("Plain");
        soundboard
            .children
            .push(sound_named("Gone", Path::new("C:/nowhere.mp3")));

        assert!(!sync_linked_folder(&mut soundboard));
        assert_eq!(names(&soundboard), ["Gone"]);
    }

    #[test]
    fn a_folder_that_cannot_be_read_leaves_its_sounds_alone() {
        let dir = tempdir();
        let folder = dir.path().join("sounds");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a.mp3"), "x").unwrap();
        let mut soundboard = linked_board(&folder);
        soundboard
            .children
            .push(sound_named("Direct", &folder.join("a.mp3")));
        soundboard
            .children
            .push(group_with(sound_named("Inside", &folder.join("b.mp3"))));
        let PlayableNode::Sound(direct) = &mut soundboard.children[0] else {
            panic!("a sound");
        };
        direct.base.keys = vec![29, 57];
        assert!(
            !sync_linked_folder(&mut soundboard),
            "the folder and the soundboard agree"
        );
        let before = soundboard.clone();

        // The drive with the folder is unplugged: nothing goes, and the sounds keep their
        // names, their hotkeys and their places, for an empty reading is no proof they are gone.
        fs::remove_dir_all(&folder).unwrap();

        assert!(!sync_linked_folder(&mut soundboard));
        assert_eq!(soundboard, before);

        // Back again: the sound still is the sound it was, none made anew at the end.
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a.mp3"), "x").unwrap();
        assert!(!sync_linked_folder(&mut soundboard));
        assert_eq!(soundboard, before);
    }

    /// A stand-in for a directory entry, which cannot be had by hand: a path, and a file type
    /// the test chooses, even one that cannot be told.
    struct FakeEntry {
        path: PathBuf,
        is_file: Result<bool, io::ErrorKind>,
    }

    impl EntryInfo for FakeEntry {
        fn path(&self) -> PathBuf {
            self.path.clone()
        }

        fn is_file(&self) -> io::Result<bool> {
            self.is_file
                .map_err(|kind| io::Error::new(kind, "the file type is beyond reach"))
        }
    }

    /// Brings the soundboard in line with a reading of the folder made of the given entries,
    /// the way `sync_linked_folder` reads the folder itself.
    fn sync_entries(
        soundboard: &mut SoundboardData,
        folder: &Path,
        entries: Vec<io::Result<FakeEntry>>,
    ) -> bool {
        sync_with_reading(soundboard, folder, audio_files_of(entries))
    }

    /// A soundboard whose two direct sounds carry a volume and hotkeys of their own, plus a
    /// group, all as the folder with `a.mp3` and `b.mp3` would mirror it.
    fn board_to_lose_sounds_from(folder: &Path) -> SoundboardData {
        let mut soundboard = linked_board(folder);
        soundboard
            .children
            .push(sound_named("Direct", &folder.join("a.mp3")));
        soundboard
            .children
            .push(sound_named("Direct too", &folder.join("b.mp3")));
        soundboard
            .children
            .push(group_with(sound_named("Inside", &folder.join("c.mp3"))));
        let PlayableNode::Sound(direct) = &mut soundboard.children[0] else {
            panic!("a sound");
        };
        direct.base.volume = 0.5;
        direct.base.keys = vec![29, 57];
        let PlayableNode::Sound(direct_too) = &mut soundboard.children[1] else {
            panic!("a sound");
        };
        direct_too.base.volume = 0.25;
        direct_too.base.keys = vec![58];
        soundboard
    }

    #[test]
    fn a_reading_that_breaks_off_part_way_leaves_the_soundboard_alone() {
        let dir = tempdir();
        let folder = dir.path().join("sounds");
        fs::create_dir(&folder).unwrap();
        // Both files are there, so a whole reading would keep both sounds as they are.
        fs::write(folder.join("a.mp3"), "x").unwrap();
        fs::write(folder.join("b.mp3"), "x").unwrap();
        let mut soundboard = board_to_lose_sounds_from(&folder);
        let before = soundboard.clone();

        // The drive goes away after the first entry: the reading never reaches b.mp3, and what
        // it got to must not stand for the folder, or b.mp3 would be taken for gone.
        let entries = vec![
            Ok(FakeEntry {
                path: folder.join("a.mp3"),
                is_file: Ok(true),
            }),
            Err(io::Error::new(
                io::ErrorKind::NotFound,
                "the network drive went away",
            )),
        ];

        assert!(
            !sync_entries(&mut soundboard, &folder, entries),
            "a broken reading changes nothing"
        );
        // Composition, order, names, volumes, and hotkeys are all as they were.
        assert_eq!(soundboard, before);
        assert_eq!(names(&soundboard), ["Direct", "Direct too", "Group"]);
    }

    #[test]
    fn a_reading_whose_file_type_cannot_be_told_leaves_the_soundboard_alone() {
        let dir = tempdir();
        let folder = dir.path().join("sounds");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a.mp3"), "x").unwrap();
        fs::write(folder.join("b.mp3"), "x").unwrap();
        let mut soundboard = board_to_lose_sounds_from(&folder);
        let before = soundboard.clone();

        // The file type of b.mp3 cannot be told, as on a drive that goes away mid-reading: the
        // reading breaks off, and b.mp3 must not be taken for gone for it.
        let entries = || {
            vec![
                Ok(FakeEntry {
                    path: folder.join("a.mp3"),
                    is_file: Ok(true),
                }),
                Ok(FakeEntry {
                    path: folder.join("b.mp3"),
                    is_file: Err(io::ErrorKind::NotFound),
                }),
            ]
        };
        assert!(audio_files_of(entries()).is_err());

        assert!(
            !sync_entries(&mut soundboard, &folder, entries()),
            "a broken reading changes nothing"
        );
        assert_eq!(soundboard, before);
        assert_eq!(names(&soundboard), ["Direct", "Direct too", "Group"]);
    }

    #[test]
    fn an_empty_folder_that_can_be_read_still_takes_its_direct_sounds_with_it() {
        let dir = tempdir();
        let folder = dir.path().join("sounds");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a.mp3"), "x").unwrap();
        let mut soundboard = linked_board(&folder);
        sync_linked_folder(&mut soundboard);
        assert_eq!(names(&soundboard), ["a"]);

        // The folder is there, and empty of sounds: the direct sound goes, as when its file
        // went; only a folder that cannot be read excuses its sounds.
        fs::remove_file(folder.join("a.mp3")).unwrap();

        assert!(sync_linked_folder(&mut soundboard));
        assert!(soundboard.children.is_empty());
    }

    #[test]
    fn the_folder_is_read_whatever_way_its_path_is_spelled() {
        let dir = tempdir();
        let folder = dir.path().join("sounds");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a.mp3"), "x").unwrap();
        let forward_slashes = PathBuf::from(format!(
            "{}/",
            folder
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/")
        ));
        let mut soundboard = linked_board(&forward_slashes);

        assert!(sync_linked_folder(&mut soundboard));

        assert_eq!(sound_path(&soundboard.children[0]), folder.join("a.mp3"));
    }

    #[cfg(windows)]
    #[test]
    fn a_file_renamed_to_another_case_is_still_the_same_file() {
        let dir = tempdir();
        let folder = dir.path().join("sounds");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("Airhorn.mp3"), "x").unwrap();
        let mut soundboard = linked_board(&folder);
        sync_linked_folder(&mut soundboard);
        let PlayableNode::Sound(airhorn) = &mut soundboard.children[0] else {
            panic!("a sound");
        };
        airhorn.base.keys = vec![29];

        fs::rename(folder.join("Airhorn.mp3"), folder.join("airhorn.mp3")).unwrap();

        // On Windows the two names are one file: the sound is neither dropped nor made anew.
        assert!(!sync_linked_folder(&mut soundboard));
        assert_eq!(names(&soundboard), ["Airhorn"]);
        let PlayableNode::Sound(airhorn) = &soundboard.children[0] else {
            panic!("a sound");
        };
        assert_eq!(airhorn.base.keys, [29]);
    }

    #[test]
    fn a_synced_soundboard_keeps_its_sounds_through_a_restart() {
        let dir = tempdir();
        let folder = dir.path().join("sounds");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a.mp3"), "x").unwrap();
        let storage = crate::storage::Storage::new(dir.path());
        let mut soundboard = linked_board(&folder);
        sync_linked_folder(&mut soundboard);
        let uuid = soundboard.children[0].uuid().to_owned();

        storage.save_soundboards(&[soundboard]).unwrap();
        let mut restarted = storage.load_soundboards().unwrap().soundboards.remove(0);

        assert_eq!(restarted.linked_folder, Some(folder.clone()));
        assert_eq!(restarted.children[0].uuid(), uuid);
        assert_eq!(sound_path(&restarted.children[0]), folder.join("a.mp3"));
        // The folder and the soundboard agree, so a restart starts no change.
        assert!(!sync_linked_folder(&mut restarted));
    }

    // --- FolderWatcher ---

    /// Every batch the watcher reported so far.
    #[derive(Clone, Default)]
    struct Recorder(Arc<Mutex<Vec<Vec<FolderChange>>>>);

    impl Recorder {
        fn batches(&self) -> Vec<Vec<FolderChange>> {
            self.0.lock().unwrap().clone()
        }

        /// Waits until a batch reports `change`.
        fn reports(&self, change: FolderChange) -> bool {
            wait_until(|| self.batches().iter().flatten().any(|seen| *seen == change))
        }
    }

    fn start(folder: &Path, recorder: &Recorder) -> FolderWatcher {
        let recorder = recorder.clone();
        FolderWatcher::start(folder, SETTLE, move |batch| {
            recorder.0.lock().unwrap().push(batch)
        })
        .unwrap()
    }

    #[test]
    fn a_watcher_reports_the_audio_files_added_to_and_removed_from_a_folder() {
        let dir = tempdir();
        let recorder = Recorder::default();
        let _watcher = start(dir.path(), &recorder);

        let airhorn = dir.path().join("airhorn.mp3");
        fs::write(&airhorn, "airhorn").unwrap();
        assert!(
            recorder.reports(FolderChange::Added(airhorn.clone())),
            "the added file was not reported: {:?}",
            recorder.batches()
        );

        fs::remove_file(&airhorn).unwrap();
        assert!(
            recorder.reports(FolderChange::Removed(airhorn)),
            "the removed file was not reported: {:?}",
            recorder.batches()
        );
    }

    #[test]
    fn a_watcher_reports_a_file_whose_extension_is_spelled_in_any_case() {
        let dir = tempdir();
        let recorder = Recorder::default();
        let _watcher = start(dir.path(), &recorder);

        let airhorn = dir.path().join("Airhorn.MP3");
        fs::write(&airhorn, "x").unwrap();
        assert!(
            recorder.reports(FolderChange::Added(airhorn.clone())),
            "the added file was not reported: {:?}",
            recorder.batches()
        );

        fs::remove_file(&airhorn).unwrap();
        assert!(
            recorder.reports(FolderChange::Removed(airhorn)),
            "the removed file was not reported: {:?}",
            recorder.batches()
        );
    }

    #[test]
    fn a_burst_of_activity_is_reported_as_one_batch() {
        let dir = tempdir();
        let recorder = Recorder::default();
        let _watcher = start(dir.path(), &recorder);

        for name in ["a.mp3", "b.wav", "c.ogg"] {
            fs::write(dir.path().join(name), "x").unwrap();
        }

        assert!(wait_until(|| recorder
            .batches()
            .iter()
            .any(|batch| batch.len() == 3)));
        assert_eq!(
            recorder.batches()[0].len(),
            3,
            "the three files come together"
        );
    }

    #[test]
    fn a_file_written_again_under_its_name_is_reported_as_added_once() {
        let dir = tempdir();
        let recorder = Recorder::default();
        let _watcher = start(dir.path(), &recorder);
        let path = dir.path().join("a.mp3");
        fs::write(&path, "first").unwrap();
        assert!(recorder.reports(FolderChange::Added(path.clone())));

        // An editor saves: the file goes and comes back under its name, in many events.
        let reported = recorder.batches().len();
        let temporary = dir.path().join("a.mp3.tmp");
        fs::write(&temporary, "second").unwrap();
        fs::remove_file(&path).unwrap();
        fs::rename(&temporary, &path).unwrap();

        assert!(wait_until(|| recorder.batches().len() > reported));
        let later: Vec<FolderChange> = recorder.batches()[reported..]
            .iter()
            .flatten()
            .cloned()
            .collect();
        assert_eq!(
            later,
            [FolderChange::Added(path)],
            "what the burst came to, once"
        );
    }

    #[test]
    fn files_that_are_no_sounds_and_subfolders_are_not_reported() {
        let dir = tempdir();
        let recorder = Recorder::default();
        let _watcher = start(dir.path(), &recorder);

        fs::write(dir.path().join("notes.txt"), "x").unwrap();
        fs::write(dir.path().join("notes.mp4"), "x").unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        fs::write(dir.path().join("sub").join("nested.mp3"), "x").unwrap();
        fs::create_dir(dir.path().join("folder.mp3")).unwrap();

        assert!(
            stays_false_for(|| !recorder.batches().is_empty()),
            "{:?}",
            recorder.batches()
        );
    }

    #[test]
    fn a_folder_that_is_not_there_cannot_be_watched() {
        let dir = tempdir();
        let nowhere = dir.path().join("nowhere");
        let error = FolderWatcher::start(&nowhere, DEBOUNCE, |_| {}).unwrap_err();
        assert!(matches!(error, CoreError::NotFound(_)), "{error}");
        assert!(error.to_string().contains("is not a folder"), "{error}");

        // Nor is a file one.
        let file = dir.path().join("a.mp3");
        fs::write(&file, "x").unwrap();
        assert!(FolderWatcher::start(&file, DEBOUNCE, |_| {}).is_err());
    }

    #[test]
    fn a_stopped_watcher_reports_no_more() {
        let dir = tempdir();
        let recorder = Recorder::default();
        let watcher = start(dir.path(), &recorder);
        let airhorn = dir.path().join("airhorn.mp3");
        fs::write(&airhorn, "x").unwrap();
        assert!(recorder.reports(FolderChange::Added(airhorn.clone())));

        watcher.stop();
        let reported = recorder.batches().len();
        fs::remove_file(&airhorn).unwrap();
        fs::write(dir.path().join("b.mp3"), "x").unwrap();

        assert!(stays_false_for(|| recorder.batches().len() > reported));
    }

    #[test]
    fn a_watcher_and_a_sync_keep_a_linked_soundboard_current() {
        let dir = tempdir();
        let folder = dir.path().join("sounds");
        fs::create_dir(&folder).unwrap();
        let soundboard = Arc::new(Mutex::new(linked_board(&folder)));
        let for_the_watcher = Arc::clone(&soundboard);
        let _watcher = FolderWatcher::start(&folder, SETTLE, move |_| {
            sync_linked_folder(&mut for_the_watcher.lock().unwrap());
        })
        .unwrap();

        let airhorn = folder.join("airhorn.mp3");
        fs::write(&airhorn, "x").unwrap();
        assert!(wait_until(
            || names(&soundboard.lock().unwrap()) == ["airhorn"]
        ));

        fs::write(folder.join("drum.wav"), "x").unwrap();
        assert!(wait_until(
            || names(&soundboard.lock().unwrap()) == ["airhorn", "drum"]
        ));

        fs::remove_file(&airhorn).unwrap();
        assert!(wait_until(|| names(&soundboard.lock().unwrap()) == ["drum"]));
    }

    #[test]
    fn a_watcher_can_be_shared_between_threads() {
        fn is_send_sync<T: Send + Sync>() {}
        is_send_sync::<FolderWatcher>();
        is_send_sync::<FolderChange>();
    }
}
