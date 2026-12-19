//! `.mspkg` packages: a soundboard together with the audio files of its sounds, in one zip
//! archive.
//!
//! The fork registers the `.mspkg` extension (`package.json`) without a format of its own, so
//! this is where the format is fixed:
//!
//! ```text
//! panel.mspkg
//! ├── soundboard.json    { "format": 1, "soundboard": { …the soundboard as `Soundboards.json`
//! │                                             saves it… } }
//! └── sounds/
//!     ├── airhorn.mp3    the audio files; a sound's `path` in the manifest is its entry
//!     └── reactions (1).wav
//! ```
//!
//! A package stands on its own: the linked folder of the soundboard is not part of it, and
//! every sound of the manifest points at a file inside the archive.

use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Component, Path, PathBuf},
};

use ms_core::{
    models::{GroupData, PlayableNode, SoundData, SoundboardData},
    ports::CoreError,
};
use serde::{Deserialize, Serialize};
use zip::{result::ZipError, write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

use crate::{
    importer::create_without_replacing, paths::path_key, persistence::replace_file_atomically_with,
    tree,
};

/// The file extension of a package.
pub const PACKAGE_EXTENSION: &str = "mspkg";

/// The version of the format this crate writes and reads.
const FORMAT: u8 = 1;
/// The entry that holds the manifest.
const MANIFEST_ENTRY: &str = "soundboard.json";
/// The folder of the archive the audio files are packed under.
const SOUNDS_DIR: &str = "sounds";
/// The largest manifest that is read from a package.
const MAX_MANIFEST_BYTES: u64 = 4 * 1024 * 1024;
/// The most any file of a package may unpack to.
const MAX_UNPACKED_BYTES: u64 = 8 * 1024 * 1024 * 1024;
/// The most all the files of a package may unpack to together.
const MAX_TOTAL_UNPACKED_BYTES: u64 = 8 * 1024 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct PackageManifest {
    format: u8,
    soundboard: SoundboardData,
}

/// Packs a soundboard into a `.mspkg` file, whole or not at all: the archive is written
/// straight into the temporary file of the atomic replacement (see
/// `replace_file_atomically_with`), so no whole package is held in memory however large it
/// is, and the file is renamed over its destination only when the package is complete.
/// Returns the files that could not be packed.
///
/// A sound whose file cannot be read (it is gone, or held by another program) is left out of
/// the package and listed in what comes back: what the package holds plays. The linked
/// folder is not exported. Packing the same soundboard twice gives the same bytes.
pub fn export_package_to_file(
    soundboard: &SoundboardData,
    path: impl AsRef<Path>,
) -> Result<Vec<PathBuf>, CoreError> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut missing = Vec::new();
    replace_file_atomically_with(path, |file| {
        missing = pack_into(soundboard, file)?;
        Ok(())
    })?;
    Ok(missing)
}

/// Packs a soundboard and the files of its sounds into `file`, closing the archive before
/// it returns. Returns the files that could not be packed.
fn pack_into(soundboard: &SoundboardData, file: &mut File) -> Result<Vec<PathBuf>, CoreError> {
    let mut packer = Packer {
        archive: ZipWriter::new(file),
        options: SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        entries: HashMap::new(),
        names: HashSet::new(),
        missing: Vec::new(),
    };
    // Only the sounds with a file make it into the manifest; a group keeps its place with what is left of its children.
    let children = soundboard
        .children
        .iter()
        .map(|child| packer.pack_node(child))
        .collect::<Result<Vec<Option<PlayableNode>>, _>>()?
        .into_iter()
        .flatten()
        .collect();
    let manifest = PackageManifest {
        format: FORMAT,
        soundboard: SoundboardData {
            base: soundboard.base.clone(),
            linked_folder: None,
            children,
        },
    };

    let json = serde_json::to_vec(&manifest)?;
    packer
        .archive
        .start_file(MANIFEST_ENTRY, packer.options)
        .map_err(from_zip)?;
    packer.archive.write_all(&json)?;
    packer.archive.finish().map_err(from_zip)?;
    Ok(packer.missing)
}

/// Unpacks a package into `sounds_dir` and returns its soundboard, with its sounds pointing at
/// the unpacked files.
///
/// The files are unpacked the way sounds are imported: a file that is already there is never
/// replaced, the new one gets a counter instead. The soundboard comes back ready to be added to
/// the list: with a uuid of its own down to every sound, so that it starts its own cycles and
/// shares no progress with the soundboard it was packed from, and without a linked folder.
///
/// A package that is not one, that is damaged, or that lacks a file its manifest refers to is
/// an error; the files unpacked before the defect was met are removed again.
pub fn import_package(
    package: impl Read + Seek,
    sounds_dir: &Path,
) -> Result<SoundboardData, CoreError> {
    let mut archive = ZipArchive::new(package).map_err(from_zip)?;
    let manifest = read_manifest(&mut archive)?;

    let mut unpacker = Unpacker {
        archive,
        sounds_dir,
        unpacked: HashMap::new(),
        created: Vec::new(),
        total_unpacked: 0,
    };
    let mut soundboard = manifest.soundboard;
    let unpacked = tree::for_each_sound_mut(&mut soundboard.children, &mut |sound| {
        unpacker.unpack(&sound.path).map(|path| sound.path = path)
    });
    if let Err(error) = unpacked {
        // No half-unpacked package is left behind.
        for path in &unpacker.created {
            let _ = fs::remove_file(path);
        }
        return Err(error);
    }

    tree::with_fresh_uuids(&mut soundboard);
    soundboard.linked_folder = None;
    Ok(soundboard)
}

fn from_zip(error: ZipError) -> CoreError {
    CoreError::Io(error.into())
}

fn read_manifest<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
) -> Result<PackageManifest, CoreError> {
    let mut entry = archive
        .by_name(MANIFEST_ENTRY)
        .map_err(|error| not_a_package(format!("it has no {MANIFEST_ENTRY}: {error}")))?;
    let mut bytes = Vec::new();
    entry
        .by_ref()
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(not_a_package(
            "its manifest is larger than any soundboard's",
        ));
    }
    let manifest: PackageManifest = serde_json::from_slice(&bytes)
        .map_err(|error| not_a_package(format!("its manifest cannot be read: {error}")))?;
    if manifest.format != FORMAT {
        return Err(CoreError::from(format!(
            "The package is of format {}, and this version reads {FORMAT}.",
            manifest.format
        )));
    }
    Ok(manifest)
}

fn not_a_package(what: impl AsRef<str>) -> CoreError {
    CoreError::from(format!(
        "This is not a soundboard package: {}.",
        what.as_ref()
    ))
}

/// Whether a path in the manifest is one of the entries a package holds: `sounds/<file name>`,
/// nothing deeper, above or outside.
fn is_entry_reference(name: &str) -> bool {
    let mut components = Path::new(name).components();
    matches!(
        (components.next(), components.next(), components.next()),
        (
            Some(Component::Normal(folder)),
            Some(Component::Normal(_)),
            None
        ) if folder.to_str() == Some(SOUNDS_DIR)
    )
}

/// Packs the files of the sounds into the archive.
struct Packer<'a> {
    archive: ZipWriter<&'a mut File>,
    options: SimpleFileOptions,
    /// The entry a file was packed under, by the identity of the file.
    entries: HashMap<PathBuf, String>,
    /// The entry names in use, so that two files with the same name get one each.
    names: HashSet<String>,
    /// The files that could not be read.
    missing: Vec<PathBuf>,
}

impl Packer<'_> {
    /// The node as the manifest holds it, with its sounds pointing at their entries; `None`
    /// for a sound without a file that can be read.
    fn pack_node(&mut self, node: &PlayableNode) -> Result<Option<PlayableNode>, CoreError> {
        Ok(match node {
            PlayableNode::Sound(sound) => self.pack_file(&sound.path)?.map(|entry| {
                PlayableNode::Sound(SoundData {
                    path: PathBuf::from(entry),
                    ..sound.clone()
                })
            }),
            PlayableNode::Group(group) => {
                let children = group
                    .children
                    .iter()
                    .map(|child| self.pack_node(child))
                    .collect::<Result<Vec<Option<PlayableNode>>, _>>()?
                    .into_iter()
                    .flatten()
                    .collect();
                Some(PlayableNode::Group(GroupData {
                    children,
                    ..group.clone()
                }))
            }
        })
    }

    /// Packs a file under `sounds/`, once however many sounds point at it, and returns its
    /// entry name; `None` when the file cannot be read.
    fn pack_file(&mut self, source: &Path) -> Result<Option<String>, CoreError> {
        let key = path_key(source);
        if let Some(entry) = self.entries.get(&key) {
            return Ok(Some(entry.clone()));
        }
        let mut file = match File::open(source) {
            Ok(file) => file,
            Err(_) => {
                self.missing.push(source.to_path_buf());
                return Ok(None);
            }
        };
        let entry = self.free_entry_name(source.file_name());
        self.archive
            .start_file(entry.clone(), self.options)
            .map_err(from_zip)?;
        io::copy(&mut file, &mut self.archive)?;
        self.entries.insert(key, entry.clone());
        Ok(Some(entry))
    }

    /// `sounds/<file name>`, with a counter when another file of the package has that name.
    fn free_entry_name(&mut self, file_name: Option<&OsStr>) -> String {
        let file_name = file_name
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (stem, extension) = match file_name.rsplit_once('.') {
            // A name that starts with the dot has no extension (`.mp3` is a stem of its own).
            Some((stem, extension)) if !stem.is_empty() => {
                (stem.to_owned(), format!(".{extension}"))
            }
            _ => (file_name.clone(), String::new()),
        };
        let mut candidate = format!("{SOUNDS_DIR}/{file_name}");
        let mut counter = 1;
        while self.names.contains(&candidate) {
            candidate = format!("{SOUNDS_DIR}/{stem} ({counter}){extension}");
            counter += 1;
        }
        self.names.insert(candidate.clone());
        candidate
    }
}

/// Unpacks the entries the manifest refers to, each once, into the sounds location.
struct Unpacker<'a, R> {
    archive: ZipArchive<R>,
    sounds_dir: &'a Path,
    /// Where an entry was unpacked to, by its name.
    unpacked: HashMap<String, PathBuf>,
    /// Every file made so far, to be removed when the package turns out to be defective.
    created: Vec<PathBuf>,
    /// What the entries unpacked so far claim to unpack to, added up.
    total_unpacked: u64,
}

impl<R: Read + Seek> Unpacker<'_, R> {
    /// Unpacks the entry a sound refers to and returns the file it is now.
    fn unpack(&mut self, reference: &Path) -> Result<PathBuf, CoreError> {
        let Some(name) = reference.to_str().filter(|name| is_entry_reference(name)) else {
            return Err(not_a_package(format!(
                "a sound refers to \"{}\", which is not a file of the package",
                reference.display()
            )));
        };
        // The same file backs several sounds: it is unpacked once.
        if let Some(path) = self.unpacked.get(name) {
            return Ok(path.clone());
        }
        let file_name = Path::new(name)
            .file_name()
            .expect("checked by is_entry_reference");
        let sounds_dir = self.sounds_dir;
        fs::create_dir_all(sounds_dir)?;
        let (path, ()) =
            create_without_replacing(sounds_dir, file_name, |path| self.extract(name, path))?;
        self.unpacked.insert(name.to_owned(), path.clone());
        self.created.push(path.clone());
        Ok(path)
    }

    fn extract(&mut self, name: &str, path: &Path) -> io::Result<()> {
        let entry = match self.archive.by_name(name) {
            Ok(entry) => entry,
            Err(ZipError::FileNotFound) => {
                return Err(io::Error::other(format!(
                    "The package does not contain \"{name}\"."
                )))
            }
            Err(error) => return Err(error.into()),
        };
        if !entry.is_file() {
            return Err(io::Error::other(format!(
                "\"{name}\" is not a file in the package."
            )));
        }
        // A package that claims more than any soundboard holds is not unpacked to find out.
        let entry_size = entry.size();
        if entry_size > MAX_UNPACKED_BYTES {
            return Err(io::Error::other(format!(
                "\"{name}\" is too large for a sound."
            )));
        }
        // Taken at its word before it is read: the files before it and this one must stay
        // within what a soundboard holds together.
        if self.total_unpacked.saturating_add(entry_size) > MAX_TOTAL_UNPACKED_BYTES {
            return Err(io::Error::other(format!(
                "\"{name}\" is too much for one package together with the files before it."
            )));
        }
        self.total_unpacked = self.total_unpacked.saturating_add(entry_size);
        let mut file = File::options().write(true).create_new(true).open(path)?;
        // The header is taken at its word only while it is read: the archive never cuts the
        // data at the size it claims, so a forged header is stopped one byte past its claim.
        let mut limited = entry.take(entry_size + 1);
        let copied = io::copy(&mut limited, &mut file);
        if matches!(&copied, Ok(copied) if *copied > entry_size) {
            // What was written of the lie is no sound.
            drop(file);
            let _ = fs::remove_file(path);
            return Err(io::Error::other(format!(
                "\"{name}\" holds more than its header says."
            )));
        }
        let unpacked = copied.map(|_| ()).and_then(|_| file.sync_all());
        drop(file);
        if let Err(error) = unpacked {
            // What a damaged entry left behind is no sound.
            let _ = fs::remove_file(path);
            return Err(error);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use ms_core::models::{BaseData, GroupBusyPolicy, GroupMode};
    use serde_json::{json, Value};

    use super::*;
    use crate::test_support::list_dir;

    fn sound(uuid: &str, name: &str, path: &Path) -> PlayableNode {
        PlayableNode::Sound(SoundData {
            base: BaseData {
                uuid: uuid.to_owned(),
                name: name.to_owned(),
                volume: 1.0,
                keys: Vec::new(),
            },
            path: path.to_path_buf(),
        })
    }

    fn group(uuid: &str, name: &str, children: Vec<PlayableNode>) -> PlayableNode {
        PlayableNode::Group(GroupData {
            base: BaseData {
                uuid: uuid.to_owned(),
                ..BaseData::new(name)
            },
            children,
            mode: GroupMode::Shuffle,
            busy_policy: GroupBusyPolicy::SkipWhenPlaying,
            progress: None,
        })
    }

    /// A soundboard of three files in a temp folder: a sound and a group with two inside.
    fn sample() -> (tempfile::TempDir, SoundboardData, Vec<PathBuf>) {
        let dir = tempfile::tempdir().unwrap();
        let files: Vec<PathBuf> = ["airhorn.mp3", "applause.wav", "drum.mp3"]
            .iter()
            .map(|name| dir.path().join(name))
            .collect();
        for (path, content) in files.iter().zip(["AIRHORN", "APPLAUSE", "DRUM"]) {
            fs::write(path, content.repeat(64)).unwrap();
        }
        let mut airhorn = sound("S1", "Airhorn", &files[0]);
        airhorn.base_mut().volume = 0.5;
        airhorn.base_mut().keys = vec![29, 57];
        let reactions = group(
            "G",
            "Reactions",
            vec![
                sound("S2", "Applause", &files[1]),
                sound("S3", "Drum", &files[2]),
            ],
        );
        let PlayableNode::Group(mut reactions) = reactions else {
            unreachable!("a group");
        };
        reactions.mode = GroupMode::Sequence;
        let board = SoundboardData {
            base: BaseData {
                uuid: "BOARD".to_owned(),
                ..BaseData::new("Default")
            },
            linked_folder: Some(PathBuf::from("D:\\Sounds")),
            children: vec![airhorn, PlayableNode::Group(reactions)],
        };
        (dir, board, files)
    }

    /// The soundboard packed into a `.mspkg` in a folder of its own: the folder, the path of
    /// the package, and the files that could not be packed.
    fn packed(board: &SoundboardData) -> (tempfile::TempDir, PathBuf, Vec<PathBuf>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("panel.mspkg");
        let missing = export_package_to_file(board, &path).unwrap();
        (dir, path, missing)
    }

    fn entry_names(package: &Path) -> Vec<String> {
        let archive = ZipArchive::new(File::open(package).unwrap()).unwrap();
        let mut names: Vec<String> = archive.file_names().map(str::to_owned).collect();
        names.sort();
        names
    }

    fn manifest_of(package: &Path) -> Value {
        let mut archive = ZipArchive::new(File::open(package).unwrap()).unwrap();
        let manifest = archive.by_name(MANIFEST_ENTRY).unwrap();
        serde_json::from_reader(manifest).unwrap()
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    /// Names and paths of every sound of a soundboard, the nested ones included.
    fn sounds_of(board: &SoundboardData) -> Vec<(String, PathBuf)> {
        let mut copy = board.clone();
        let mut out = Vec::new();
        tree::for_each_sound_mut(&mut copy.children, &mut |sound| {
            out.push((sound.base.name.clone(), sound.path.clone()));
            Ok::<(), ()>(())
        })
        .unwrap();
        out
    }

    fn uuids_of(board: &SoundboardData) -> Vec<String> {
        fn walk(node: &PlayableNode, out: &mut Vec<String>) {
            out.push(node.uuid().to_owned());
            if let PlayableNode::Group(group) = node {
                for child in &group.children {
                    walk(child, out);
                }
            }
        }
        let mut out = vec![board.base.uuid.clone()];
        for child in &board.children {
            walk(child, &mut out);
        }
        out
    }

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in entries {
            archive
                .start_file(
                    *name,
                    SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
                )
                .unwrap();
            archive.write_all(bytes).unwrap();
        }
        archive.finish().unwrap().into_inner()
    }

    fn manifest_bytes(soundboard: Value) -> Vec<u8> {
        serde_json::to_vec(&json!({ "format": FORMAT, "soundboard": soundboard })).unwrap()
    }

    #[test]
    fn a_package_round_trips_a_soundboard_with_its_files() {
        let (_dir, board, files) = sample();
        let sounds_dir = tempfile::tempdir().unwrap();

        let (_package_dir, package, missing) = packed(&board);
        assert!(missing.is_empty());

        // The layout of the format: the manifest, and the files under sounds/.
        assert_eq!(
            entry_names(&package),
            [
                "soundboard.json",
                "sounds/airhorn.mp3",
                "sounds/applause.wav",
                "sounds/drum.mp3"
            ]
        );
        let manifest = manifest_of(&package);
        assert_eq!(manifest["format"], 1);
        let packed_board = &manifest["soundboard"];
        assert_eq!(packed_board["uuid"], "BOARD");
        assert_eq!(
            packed_board["linkedFolder"],
            Value::Null,
            "a package stands on its own"
        );
        assert_eq!(packed_board["sounds"][0]["path"], "sounds/airhorn.mp3");
        assert_eq!(
            packed_board["sounds"][1]["playables"][0]["path"],
            "sounds/applause.wav"
        );

        let imported = import_package(File::open(&package).unwrap(), sounds_dir.path()).unwrap();

        assert_eq!(
            list_dir(sounds_dir.path()),
            ["airhorn.mp3", "applause.wav", "drum.mp3"]
        );
        let [airhorn, reactions, ..] = imported.children.as_slice() else {
            unreachable!("the soundboard has two children");
        };
        assert_eq!(airhorn.base().name, "Airhorn");
        assert_eq!(airhorn.base().volume, 0.5);
        assert_eq!(airhorn.base().keys, [29, 57]);
        let PlayableNode::Group(reactions) = reactions else {
            panic!("a group");
        };
        assert_eq!(reactions.base.name, "Reactions");
        assert_eq!(reactions.mode, GroupMode::Sequence);
        assert_eq!(reactions.busy_policy, GroupBusyPolicy::SkipWhenPlaying);
        for (name, path) in sounds_of(&imported) {
            let content = read(&path);
            assert!(
                content == name.to_uppercase().repeat(64),
                "{name} came back as {content:?}"
            );
            assert!(
                path.starts_with(sounds_dir.path()),
                "{name} is not inside the sounds location"
            );
        }
        // The original files are not touched.
        for file in &files {
            assert!(file.exists());
        }

        // The soundboard is the caller's own: new uuids all the way down, no linked folder.
        assert_eq!(imported.linked_folder, None);
        let uuids = uuids_of(&imported);
        assert_eq!(uuids.len(), 5);
        assert!(uuids.iter().all(|uuid| !uuids_of(&board).contains(uuid)));
    }

    #[test]
    fn packing_the_same_soundboard_twice_gives_the_same_package() {
        let (_dir, board, _files) = sample();
        let (_first_dir, first, _first_missing) = packed(&board);
        let (_second_dir, second, _second_missing) = packed(&board);
        assert_eq!(fs::read(&first).unwrap(), fs::read(&second).unwrap());
    }

    #[test]
    fn a_package_is_written_to_its_file_whole() {
        let (_dir, board, _files) = sample();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("export").join("panel.mspkg");

        assert!(export_package_to_file(&board, &path).unwrap().is_empty());

        assert_eq!(entry_names(&path).len(), 4);
        assert!(list_dir(&dir.path().join("export")) == ["panel.mspkg"]);

        // From the file, the way the application opens one.
        let sounds_dir = tempfile::tempdir().unwrap();
        let imported = import_package(File::open(&path).unwrap(), sounds_dir.path()).unwrap();
        assert_eq!(sounds_of(&imported).len(), 3);
    }

    #[test]
    fn sounds_whose_file_cannot_be_read_are_left_out_and_reported() {
        let (dir, mut board, _files) = sample();
        let gone = dir.path().join("gone.mp3");
        let nowhere = dir.path().join("nowhere.wav");
        board.children.push(sound("S4", "Gone", &gone));
        board.children.push(group(
            "G2",
            "Half empty",
            vec![
                sound("S5", "There", &dir.path().join("airhorn.mp3")),
                sound("S6", "Not there", &nowhere),
            ],
        ));

        let (_package_dir, package, missing) = packed(&board);

        assert_eq!(missing, vec![gone, nowhere]);
        let imported =
            import_package(File::open(&package).unwrap(), &dir.path().join("unpacked")).unwrap();
        // The sounds without a file are not in the package; a group keeps the children that have one.
        assert_eq!(
            sounds_of(&imported)
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["Airhorn", "Applause", "Drum", "There"]
        );
    }

    #[test]
    fn one_file_backing_several_sounds_is_packed_and_unpacked_once() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("shared.mp3");
        fs::write(&file, "shared").unwrap();
        let board = SoundboardData {
            base: BaseData::new("Shared"),
            linked_folder: None,
            children: vec![
                sound("S1", "First", &file),
                sound("S2", "Second", &file),
                // Another spelling of the same file.
                sound(
                    "S3",
                    "Third",
                    &PathBuf::from(file.to_string_lossy().to_uppercase()),
                ),
            ],
        };
        let sounds_dir = dir.path().join("sounds");

        let (_package_dir, package, _missing) = packed(&board);
        assert_eq!(
            entry_names(&package),
            ["soundboard.json", "sounds/shared.mp3"]
        );

        let imported = import_package(File::open(&package).unwrap(), &sounds_dir).unwrap();
        let paths: HashSet<PathBuf> = sounds_of(&imported)
            .into_iter()
            .map(|(_, path)| path)
            .collect();
        assert_eq!(
            paths.len(),
            1,
            "every sound points at the one unpacked file"
        );
        assert_eq!(list_dir(&sounds_dir), ["shared.mp3"]);
    }

    #[test]
    fn two_files_with_the_same_name_get_an_entry_each() {
        let dir = tempfile::tempdir().unwrap();
        let from_a = dir.path().join("a").join("x.mp3");
        let from_b = dir.path().join("b").join("x.mp3");
        for (path, content) in [(&from_a, "from a"), (&from_b, "from b")] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        let board = SoundboardData {
            base: BaseData::new("Twins"),
            linked_folder: None,
            children: vec![sound("S1", "a", &from_a), sound("S2", "b", &from_b)],
        };
        let sounds_dir = dir.path().join("sounds");

        let (_package_dir, package, _missing) = packed(&board);
        assert_eq!(
            entry_names(&package),
            ["soundboard.json", "sounds/x (1).mp3", "sounds/x.mp3"]
        );

        let imported = import_package(File::open(&package).unwrap(), &sounds_dir).unwrap();
        for ((_, path), content) in sounds_of(&imported).iter().zip(["from a", "from b"]) {
            assert_eq!(read(path), content);
        }
        assert_eq!(list_dir(&sounds_dir), ["x (1).mp3", "x.mp3"]);
    }

    #[test]
    fn unpacking_never_replaces_a_file_that_is_already_there() {
        let (_dir, board, _files) = sample();
        let sounds_dir = tempfile::tempdir().unwrap();
        fs::write(
            sounds_dir.path().join("airhorn.mp3"),
            "another program wrote this",
        )
        .unwrap();

        let (_package_dir, package, _missing) = packed(&board);
        let imported = import_package(File::open(&package).unwrap(), sounds_dir.path()).unwrap();

        assert_eq!(
            read(&sounds_dir.path().join("airhorn.mp3")),
            "another program wrote this"
        );
        assert_eq!(
            list_dir(sounds_dir.path()),
            ["airhorn (1).mp3", "airhorn.mp3", "applause.wav", "drum.mp3"]
        );
        let (name, path) = &sounds_of(&imported)[0];
        assert_eq!(name, "Airhorn");
        assert_eq!(*path, sounds_dir.path().join("airhorn (1).mp3"));
    }

    #[test]
    fn a_package_imported_twice_gives_two_soundboards_of_their_own() {
        let (_dir, board, _files) = sample();
        let sounds_dir = tempfile::tempdir().unwrap();
        let (_package_dir, package, _missing) = packed(&board);

        let first = import_package(File::open(&package).unwrap(), sounds_dir.path()).unwrap();
        let second = import_package(File::open(&package).unwrap(), sounds_dir.path()).unwrap();

        // Their uuids do not meet, so each starts its own cycles.
        assert!(uuids_of(&first)
            .iter()
            .all(|uuid| !uuids_of(&second).contains(uuid)));
        // Their files do not meet either.
        let first_paths: HashSet<PathBuf> = sounds_of(&first)
            .into_iter()
            .map(|(_, path)| path)
            .collect();
        assert!(sounds_of(&second)
            .iter()
            .all(|(_, path)| !first_paths.contains(path)));
        assert_eq!(list_dir(sounds_dir.path()).len(), 6);
    }

    // --- Packages that are not ones ---

    #[test]
    fn something_that_is_not_an_archive_is_not_a_package() {
        let sounds_dir = tempfile::tempdir().unwrap();
        let error =
            import_package(Cursor::new(b"not a zip".as_slice()), sounds_dir.path()).unwrap_err();
        assert!(error.to_string().contains("archive"), "{error}");
        // Nothing was made of it.
        assert!(list_dir(sounds_dir.path()).is_empty());
    }

    #[test]
    fn an_archive_without_a_manifest_or_of_another_format_is_not_a_package() {
        let sounds_dir = tempfile::tempdir().unwrap();

        let no_manifest = zip_of(&[("sounds/x.mp3", b"x")]);
        let error =
            import_package(Cursor::new(no_manifest.as_slice()), sounds_dir.path()).unwrap_err();
        assert!(
            error.to_string().contains("it has no soundboard.json"),
            "{error}"
        );

        let other_format = zip_of(&[(
            MANIFEST_ENTRY,
            &serde_json::to_vec(&json!({ "format": 99, "soundboard": {} })).unwrap(),
        )]);
        let error =
            import_package(Cursor::new(other_format.as_slice()), sounds_dir.path()).unwrap_err();
        assert!(error.to_string().contains("of format 99"), "{error}");

        assert!(list_dir(sounds_dir.path()).is_empty());
    }

    #[test]
    fn a_sound_referring_to_a_file_the_package_does_not_hold_is_an_error() {
        let sounds_dir = tempfile::tempdir().unwrap();
        // The first sound's file is there and gets unpacked before the second one is missed.
        let package = zip_of(&[
            (
                MANIFEST_ENTRY,
                &manifest_bytes(json!({
                    "name": "Holey", "sounds": [
                        { "name": "a", "path": "sounds/a.mp3" },
                        { "name": "b", "path": "sounds/b.mp3" }
                    ]
                })),
            ),
            ("sounds/a.mp3", b"a"),
        ]);

        let error = import_package(Cursor::new(package.as_slice()), sounds_dir.path()).unwrap_err();

        assert!(error.to_string().contains("sounds/b.mp3"), "{error}");
        // What was unpacked before the defect is removed again.
        assert!(list_dir(sounds_dir.path()).is_empty());

        // A reference outside sounds/ is not looked for at all.
        let escaping = zip_of(&[
            (
                MANIFEST_ENTRY,
                &manifest_bytes(
                    json!({ "name": "Escape", "sounds": [{ "name": "x", "path": "../../x.mp3" }] }),
                ),
            ),
            ("../../x.mp3", b"x"),
        ]);
        let error =
            import_package(Cursor::new(escaping.as_slice()), sounds_dir.path()).unwrap_err();
        assert!(
            error.to_string().contains("not a file of the package"),
            "{error}"
        );
        assert!(list_dir(sounds_dir.path()).is_empty());
    }

    /// A stored package holding `manifest` and a one-byte file under each of `sounds`, which
    /// claim to unpack to `claimed` bytes each.
    fn zip_claiming(manifest: &[u8], sounds: &[&str], claimed: u32) -> Vec<u8> {
        let package = zip_of(
            std::iter::once((MANIFEST_ENTRY, manifest))
                .chain(sounds.iter().map(|name| (*name, "x".as_bytes())))
                .collect::<Vec<_>>()
                .as_slice(),
        );
        with_claimed_sizes(&package, |name, size| {
            // The manifest is left as it is: it is read before any sound.
            if name != MANIFEST_ENTRY.as_bytes() {
                size.copy_from_slice(&claimed.to_le_bytes());
            }
        })
    }

    /// Rewrites what the central directory of `package` claims its entries unpack to: `adjust`
    /// gets every entry's name and its uncompressed-size field to write over, which is where
    /// an archive says what its entries hold.
    fn with_claimed_sizes(package: &[u8], adjust: impl Fn(&[u8], &mut [u8])) -> Vec<u8> {
        const SIGNATURE: [u8; 4] = 0x0201_4b50u32.to_le_bytes();
        const HEADER: usize = 46;
        let mut bytes = package.to_vec();
        let mut at = bytes
            .windows(SIGNATURE.len())
            .position(|window| window == SIGNATURE)
            .expect("a central directory");
        while bytes.len() - at >= HEADER {
            let word = |offset: usize| {
                u32::from_le_bytes(bytes[at + offset..at + offset + 4].try_into().unwrap())
            };
            assert_eq!(
                bytes[at..at + 4],
                SIGNATURE,
                "the entries of the central directory follow each other"
            );
            let name = word(28) as usize;
            let extra = word(30) as usize;
            let comment = word(32) as usize;
            let entry_name = bytes[at + HEADER..at + HEADER + name].to_vec();
            let mut size = bytes[at + 24..at + 28].to_vec();
            adjust(&entry_name, &mut size);
            bytes[at + 24..at + 28].copy_from_slice(&size);
            at += HEADER + name + extra + comment;
        }
        bytes
    }

    #[test]
    fn a_package_that_unpacks_to_more_than_a_soundboard_holds_is_not_unpacked() {
        let sounds_dir = tempfile::tempdir().unwrap();
        let gib = 1024 * 1024 * 1024u32;
        let manifest = manifest_bytes(json!({
            "name": "Heavy",
            "sounds": [
                { "name": "a", "path": "sounds/a.mp3" },
                { "name": "b", "path": "sounds/b.mp3" },
                { "name": "c", "path": "sounds/c.mp3" }
            ]
        }));
        let sounds = ["sounds/a.mp3", "sounds/b.mp3", "sounds/c.mp3"];
        // Each file is within the limit of one; the first two are unpacked, and the third
        // takes the total past the budget.
        let package = zip_claiming(&manifest, &sounds, 3 * gib);
        let error = import_package(Cursor::new(package.as_slice()), sounds_dir.path()).unwrap_err();

        assert!(error.to_string().contains("sounds/c.mp3"), "{error}");
        assert!(
            error.to_string().contains("too much for one package"),
            "{error}"
        );
        // What was unpacked before it is not left behind either.
        assert!(list_dir(sounds_dir.path()).is_empty());

        // The manifest counts for nothing: under the budget together, the package is unpacked.
        let package = zip_claiming(&manifest, &sounds, 2 * gib);
        let imported = import_package(Cursor::new(package.as_slice()), sounds_dir.path()).unwrap();
        assert_eq!(sounds_of(&imported).len(), 3);
        assert_eq!(list_dir(sounds_dir.path()), ["a.mp3", "b.mp3", "c.mp3"]);
    }

    #[test]
    fn a_damaged_file_takes_the_whole_package_down_with_it() {
        let (_dir, board, _files) = sample();
        let (_package_dir, package, _missing) = packed(&board);
        let sounds_dir = tempfile::tempdir().unwrap();

        // A byte of one audio entry goes bad, the way a broken download or disk gives it.
        let mut bytes = fs::read(&package).unwrap();
        let start = {
            let mut archive = ZipArchive::new(Cursor::new(&bytes)).unwrap();
            let entry = archive.by_name("sounds/drum.mp3").unwrap();
            entry.data_start() + entry.compressed_size() / 2
        };
        bytes[start as usize] ^= 0xff;

        let error = import_package(Cursor::new(bytes.as_slice()), sounds_dir.path()).unwrap_err();

        // The entry is found out on the way: its data is not what the archive says it is.
        assert!(
            matches!(&error, CoreError::Io(damage) if matches!(damage.kind(), io::ErrorKind::InvalidData | io::ErrorKind::InvalidInput)),
            "{error}"
        );
        // The sounds that were fine before it are not left behind either.
        assert!(list_dir(sounds_dir.path()).is_empty());
    }

    #[test]
    fn a_header_that_lies_about_its_size_is_found_out_while_reading() {
        let (_dir, board, _files) = sample();
        let (package_dir, package, _missing) = packed(&board);
        let sounds_dir = tempfile::tempdir().unwrap();

        // The header of every file is rewritten down to a few bytes; the data is what a real
        // export packed, and decompresses to far more than the header admits. A claim this
        // small passes every check, so only the read itself can find the lie out.
        let original = fs::read(&package).unwrap();
        let forged = with_claimed_sizes(&original, |name, size| {
            if name.starts_with(b"sounds/") {
                size.copy_from_slice(&4u32.to_le_bytes());
            }
        });
        let forged_path = package_dir.path().join("forged.mspkg");
        fs::write(&forged_path, &forged).unwrap();

        let error =
            import_package(File::open(&forged_path).unwrap(), sounds_dir.path()).unwrap_err();

        assert!(
            error.to_string().contains("more than its header says"),
            "{error}"
        );
        // What was written of the lying entry is not left behind.
        assert!(list_dir(sounds_dir.path()).is_empty());
    }

    #[test]
    fn a_failed_export_leaves_no_temporary_file_behind() {
        let (_dir, board, _files) = sample();
        let dir = tempfile::tempdir().unwrap();
        // The destination is taken by a folder: nothing can be renamed over it.
        let destination = dir.path().join("taken");
        fs::create_dir(&destination).unwrap();

        assert!(export_package_to_file(&board, &destination).is_err());

        // The folder stands, and no temporary file is left next to it.
        assert!(list_dir(dir.path()) == ["taken"]);
    }
}
