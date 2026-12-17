//! The files that were decoded lately, kept decoded: a sound that plays again starts on the
//! next callback instead of waiting for a decoder.
//!
//! Only short files are kept, and only as many as fit in the budget; when it is full, the
//! file that was played longest ago makes room for the new one.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::SystemTime,
};

use crate::decoder::PcmBuffer;

/// A file as it is on the disk. One that was rewritten since is another entry: the PCM
/// decoded before is not what plays now.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct FileKey {
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
}

impl FileKey {
    /// The file at `path` as it is now. One that cannot be looked at is known by its path
    /// alone: there is nothing to decode in it anyway.
    pub(crate) fn of(path: &Path) -> Self {
        let metadata = std::fs::metadata(path).ok();
        Self {
            path: path.to_path_buf(),
            len: metadata.as_ref().map_or(0, |metadata| metadata.len()),
            modified: metadata.and_then(|metadata| metadata.modified().ok()),
        }
    }
}

#[derive(Debug)]
struct Kept {
    pcm: Arc<PcmBuffer>,
    bytes: usize,
    /// When the file was last played or added; the smaller, the longer ago.
    used: u64,
}

#[derive(Debug, Default)]
struct Entries {
    files: Vec<(FileKey, Kept)>,
    clock: u64,
    bytes: usize,
}

/// The decoded files, with what they take up.
#[derive(Debug)]
pub(crate) struct PcmCache {
    budget_bytes: usize,
    longest_file_bytes: usize,
    entries: Mutex<Entries>,
}

impl PcmCache {
    pub(crate) fn new(budget_bytes: usize, longest_file_bytes: usize) -> Self {
        Self {
            budget_bytes,
            longest_file_bytes,
            entries: Mutex::new(Entries::default()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Entries> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The file decoded, if it was kept.
    pub(crate) fn get(&self, key: &FileKey) -> Option<Arc<PcmBuffer>> {
        let mut entries = self.lock();
        let index = entries.files.iter().position(|(kept, _)| kept == key)?;
        if !entries.files[index].1.pcm.is_decoded() {
            let (_, gone) = entries.files.remove(index);
            entries.bytes -= gone.bytes;
            return None;
        }
        entries.clock += 1;
        entries.files[index].1.used = entries.clock;
        Some(entries.files[index].1.pcm.clone())
    }

    /// Keeps the file decoded, unless it is too long a one to keep.
    pub(crate) fn insert(&self, key: FileKey, pcm: &Arc<PcmBuffer>) {
        if !pcm.is_decoded() {
            return;
        }
        let bytes = pcm.size_bytes();

        let mut entries = self.lock();
        // What was kept of the file gives way to what it is now: the file plays the same the
        // next time either way, but what it takes up may have changed.
        if let Some(index) = entries.files.iter().position(|(kept, _)| *kept == key) {
            let (_, gone) = entries.files.remove(index);
            entries.bytes -= gone.bytes;
        }
        // Too long a file is not kept, and one that was kept and grew too long is kept no more.
        if bytes > self.longest_file_bytes {
            return;
        }

        entries.clock += 1;
        let used = entries.clock;
        entries.bytes += bytes;
        entries.files.push((
            key,
            Kept {
                pcm: pcm.clone(),
                bytes,
                used,
            },
        ));

        // Past the budget, the file played longest ago is dropped.
        while entries.bytes > self.budget_bytes {
            let Some(oldest) = entries
                .files
                .iter()
                .enumerate()
                .min_by_key(|(_, (_, kept))| kept.used)
                .map(|(index, _)| index)
            else {
                break;
            };
            let (_, gone) = entries.files.remove(oldest);
            entries.bytes -= gone.bytes;
        }
    }

    /// How many files are kept.
    pub(crate) fn len(&self) -> usize {
        self.lock().files.len()
    }

    /// The memory the kept files take up.
    pub(crate) fn bytes(&self) -> usize {
        self.lock().bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A decoded mono file of `frames` frames, 4 bytes each.
    fn decoded(frames: usize) -> Arc<PcmBuffer> {
        Arc::new(PcmBuffer::from_samples(vec![0.0; frames], 48_000, 1))
    }

    fn key(name: &str, len: u64) -> FileKey {
        FileKey {
            path: PathBuf::from(name),
            len,
            modified: None,
        }
    }

    #[test]
    fn a_file_comes_back_decoded() {
        let cache = PcmCache::new(120, 80);
        let file = key(r"C:\Sounds\airhorn.mp3", 10);
        assert!(cache.get(&file).is_none());

        let pcm = decoded(10);
        cache.insert(file.clone(), &pcm);
        assert!(Arc::ptr_eq(&cache.get(&file).unwrap(), &pcm));
        assert_eq!((cache.len(), cache.bytes()), (1, 40));
    }

    #[test]
    fn a_rewritten_file_is_another_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("airhorn.mp3");

        std::fs::write(&path, [0u8; 100]).unwrap();
        let before = FileKey::of(&path);
        assert_eq!(before.len, 100);
        // Nothing changed: the same file.
        assert_eq!(FileKey::of(&path), before);

        std::fs::write(&path, [0u8; 200]).unwrap();
        assert_ne!(FileKey::of(&path), before);

        // A file that is not there has a key of its own, and only one.
        let missing = dir.path().join("gone.mp3");
        assert_eq!(FileKey::of(&missing), FileKey::of(&missing));
        assert_eq!(FileKey::of(&missing).len, 0);
    }

    #[test]
    fn the_file_played_longest_ago_makes_room() {
        // Room for three files of 10 frames, 40 bytes each.
        let cache = PcmCache::new(120, 80);
        for name in ["a", "b", "c"] {
            cache.insert(key(name, 10), &decoded(10));
        }
        assert_eq!(cache.len(), 3);

        // `a` was played after the others: `b` is the one that goes.
        cache.get(&key("a", 10));
        cache.insert(key("d", 10), &decoded(10));
        assert_eq!(cache.len(), 3);
        assert!(cache.get(&key("b", 10)).is_none());
        // A lookup is a play too, so `a` is now the one played last.
        assert!(cache.get(&key("a", 10)).is_some());

        // A big file fits on its own, and costs the others their place: `c`, and `d`, which
        // nobody played since.
        cache.insert(key("e", 20), &decoded(20));
        assert_eq!(cache.len(), 2);
        assert!(cache.get(&key("e", 20)).is_some());
        assert!(cache.get(&key("a", 10)).is_some());
        assert!(cache.get(&key("d", 10)).is_none());
        assert!(cache.get(&key("c", 10)).is_none());
        assert_eq!(cache.bytes(), 120);
    }

    #[test]
    fn a_file_too_long_is_not_kept() {
        // Twenty frames are the longest file kept.
        let cache = PcmCache::new(400, 80);
        cache.insert(key("long", 21), &decoded(21));
        assert_eq!(cache.len(), 0);

        // One that was kept and grows is dropped, with what it took up.
        cache.insert(key("grows", 10), &decoded(10));
        assert_eq!((cache.len(), cache.bytes()), (1, 40));
        cache.insert(key("grows", 10), &decoded(21));
        assert_eq!((cache.len(), cache.bytes()), (0, 0));
    }

    #[test]
    fn a_file_that_is_not_decoded_to_its_end_is_not_kept() {
        // Forty frames are 160 bytes, and they fit.
        let cache = PcmCache::new(400, 400);
        let pcm = Arc::new(PcmBuffer::empty(48_000, 1, None));
        cache.insert(key("filling", 10), &pcm);
        assert_eq!(cache.len(), 0);

        pcm.push(&[0.5; 40]);
        pcm.finish();
        cache.insert(key("filling", 10), &pcm);
        assert_eq!(cache.bytes(), 160);
    }
}
