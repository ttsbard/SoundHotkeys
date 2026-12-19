//! The safe transfer of the sounds folder to a new location
//! (`docs/roadmaps/10-folders.md`, after `storage_transfer.rs` of `app-tts-v2`).
//!
//! The whole of the sounds folder is copied, recursively and in chunks, with the progress
//! reported per chunk. The source files are deleted only after the copy is complete and the
//! profile (`settings.json`, `soundboards.json`) is saved, and only the ones that are still
//! what they were when they were copied. A failure of the copy or of the save removes what
//! this call created, and the source stays as it was, ready for another attempt.
//!
//! The paths are validated anew on every transfer: what [`build_transfer_plan`] answers is
//! advisory, good for a `prepare` alone.

use std::collections::hash_map::DefaultHasher;
use std::hash::Hasher;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

const COPY_CHUNK_SIZE: usize = 1024 * 1024;

/// Why a transfer does not go ahead.
#[derive(Debug)]
pub(crate) enum TransferError {
    /// Both sides hold sounds: nothing is merged by itself, the user is to decide.
    ManualTransferRequired,
    /// A path, or the filesystem under it, refused the transfer. The text is for the logs;
    /// the window reads a message of its own under the code of the error.
    Failed(String),
}

impl std::fmt::Display for TransferError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ManualTransferRequired => {
                formatter.write_str("the source and the target both contain sounds")
            }
            Self::Failed(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for TransferError {}

impl From<std::io::Error> for TransferError {
    fn from(error: std::io::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

pub(crate) type TransferResult<T> = Result<T, TransferError>;

fn failed(message: impl Into<String>) -> TransferError {
    TransferError::Failed(message.into())
}

/// The phases of a transfer, as the progress event names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransferPhase {
    Preparing,
    Copying,
    Finalizing,
}

impl TransferPhase {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Preparing => "preparing",
            Self::Copying => "copying",
            Self::Finalizing => "finalizing",
        }
    }
}

/// A file to copy: where it is under the source, and how much of it there is.
#[derive(Debug)]
struct FileToCopy {
    rel: PathBuf,
    size: u64,
}

/// What a transfer copies, where to, and how much of it there is all in all.
#[derive(Debug)]
pub(crate) struct TransferPlan {
    source_root: PathBuf,
    target_root: PathBuf,
    files: Vec<FileToCopy>,
    pub(crate) total_bytes: u64,
}

/// Splits the plan from its execution: the paths are validated and the source scanned, and
/// nothing is created yet. The answer names what a transfer would copy, and how much of it.
pub(crate) fn build_transfer_plan(
    source_root: &Path,
    target_root: &Path,
    config_dir: &Path,
) -> TransferResult<TransferPlan> {
    require_absolute(source_root, "the sounds folder")?;
    require_absolute(target_root, "the target folder")?;
    // A link in the way is not followed: what it points at is not what is moved.
    ensure_no_reparse(source_root)?;
    ensure_no_reparse(target_root)?;

    let source_canon = canonical_or_nearest(source_root)?;
    let target_canon = canonical_or_nearest(target_root)?;
    let config_canon = canonical_or_nearest(config_dir)?;

    // The same folder twice moves nothing; either inside the other would copy a folder into
    // itself, one level deeper on every attempt.
    reject_nested(&source_canon, &target_canon)?;
    // The folder of the profile holds the settings and the soundboards: sounds are not dumped
    // over them. The standard sounds folder is inside it, and stays allowed.
    if paths_equal(&target_canon, &config_canon) {
        return Err(failed(format!(
            "the target folder is the configuration folder: {}",
            target_canon.display()
        )));
    }
    if is_ancestor_of(&target_canon, &config_canon) {
        return Err(failed(format!(
            "the configuration folder {} is inside the target folder {}",
            config_canon.display(),
            target_canon.display()
        )));
    }

    let files = collect_files(source_root, target_root)?;
    let total_bytes = files.iter().map(|file| file.size).sum();
    Ok(TransferPlan {
        source_root: source_root.to_path_buf(),
        target_root: target_root.to_path_buf(),
        files,
        total_bytes,
    })
}

/// Executes a plan: the target is created, every file is copied in chunks with the progress
/// said as it goes, `persist` saves the profile once the copy is whole, and then the sources
/// that did not change while they were copied are deleted. A failure of the copy or of the
/// save removes what this call created.
pub(crate) fn execute_transfer(
    plan: TransferPlan,
    progress: &mut dyn FnMut(TransferPhase, u64, u64),
    persist: impl FnOnce() -> Result<(), String>,
) -> TransferResult<()> {
    let total = plan.total_bytes;
    progress(TransferPhase::Preparing, 0, total);

    let mut completed: u64 = 0;
    let mut created_files: Vec<PathBuf> = Vec::new();
    let mut created_dirs: Vec<PathBuf> = Vec::new();
    // What was copied, with its size and its hash: what a source file must still be when
    // it is deleted.
    let mut snapshot: Vec<(PathBuf, u64, u64)> = Vec::new();

    let copy_result = (|| -> TransferResult<()> {
        ensure_dir_created(&plan.target_root, &mut created_dirs)?;
        for file in &plan.files {
            let source = plan.source_root.join(&file.rel);
            let target = plan.target_root.join(&file.rel);
            // Nothing is overwritten: a conflict was seen in the plan, and one that appears
            // since stops the transfer all the same.
            if target.exists() {
                return Err(failed(format!(
                    "the target already holds {}: it is left as it is",
                    target.display()
                )));
            }
            if let Some(parent) = target.parent() {
                ensure_dir_created(parent, &mut created_dirs)?;
            }
            ensure_no_reparse(&source)?;
            ensure_no_reparse(&target)?;
            let mut writer = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)
                .map_err(|error| {
                    failed(format!(
                        "{} could not be created: {error}",
                        target.display()
                    ))
                })?;
            created_files.push(target.clone());
            let (copied, hash) = copy_file_chunked(&source, &target, &mut writer, |delta| {
                completed += delta;
                progress(TransferPhase::Copying, completed, total);
            })?;
            if copied != file.size {
                return Err(failed(format!(
                    "{} changed while it was being copied",
                    source.display()
                )));
            }
            snapshot.push((source, file.size, hash));
        }
        Ok(())
    })();

    if let Err(error) = copy_result {
        cleanup_created(&created_files, &created_dirs);
        return Err(error);
    }

    progress(TransferPhase::Finalizing, completed, total);

    // The profile first: it names the new folder, and only then do the old files go away.
    if let Err(message) = persist() {
        cleanup_created(&created_files, &created_dirs);
        return Err(TransferError::Failed(message));
    }

    // A source file that is still what was copied goes away; one that changed stays.
    for (source, size, hash) in &snapshot {
        if source_unchanged(source, *size, *hash) {
            let _ = std::fs::remove_file(source);
        }
    }
    remove_empty_dirs_bottom_up(&plan.source_root);
    Ok(())
}

// ============================ path validation ============================

fn require_absolute(path: &Path, label: &str) -> TransferResult<()> {
    if !path.is_absolute() {
        return Err(failed(format!(
            "{label} must be an absolute path: {}",
            path.display()
        )));
    }
    if path
        .components()
        .any(|component| component == Component::ParentDir)
    {
        return Err(failed(format!(
            "{label} must not contain parent traversal: {}",
            path.display()
        )));
    }
    Ok(())
}

#[cfg(windows)]
fn normalize_key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .to_lowercase()
        .trim_end_matches('\\')
        .to_owned()
}

/// Whether two paths name the same folder, however they are spelled: the separators of the
/// platform, the case of Windows, a separator at the end.
fn paths_equal(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        normalize_key(a) == normalize_key(b)
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

/// Whether `parent` is a folder `child` is inside, and not the folder itself.
fn is_ancestor_of(parent: &Path, child: &Path) -> bool {
    #[cfg(windows)]
    {
        let parent = normalize_key(parent);
        let child = normalize_key(child);
        child.starts_with(&parent)
            && child.len() > parent.len()
            && child[parent.len()..].starts_with('\\')
    }
    #[cfg(not(windows))]
    {
        child.starts_with(parent) && child != parent
    }
}

fn reject_nested(a: &Path, b: &Path) -> TransferResult<()> {
    if paths_equal(a, b) {
        return Err(failed(format!(
            "both folders are {}: nothing is moved",
            a.display()
        )));
    }
    if is_ancestor_of(a, b) {
        return Err(failed(format!(
            "the target {} is inside the source {}",
            b.display(),
            a.display()
        )));
    }
    if is_ancestor_of(b, a) {
        return Err(failed(format!(
            "the source {} is inside the target {}",
            a.display(),
            b.display()
        )));
    }
    Ok(())
}

/// Canonicalizes a path; one that is not there yet is resolved through the nearest ancestor
/// that is, with the missing parts of the name added to what they would be.
fn canonical_or_nearest(path: &Path) -> TransferResult<PathBuf> {
    if let Ok(canonical) = std::fs::canonicalize(path) {
        return Ok(canonical);
    }
    let mut ancestor = path;
    let mut missing: Vec<std::ffi::OsString> = Vec::new();
    loop {
        match std::fs::canonicalize(ancestor) {
            Ok(canonical) => {
                let mut resolved = canonical;
                for part in missing.iter().rev() {
                    resolved.push(part);
                }
                return Ok(resolved);
            }
            Err(_) => match (ancestor.parent(), ancestor.file_name()) {
                (Some(parent), Some(name)) => {
                    missing.push(name.to_os_string());
                    ancestor = parent;
                }
                _ => {
                    return Err(failed(format!(
                        "no ancestor of {} could be resolved",
                        path.display()
                    )))
                }
            },
        }
    }
}

#[cfg(windows)]
fn is_reparse_meta(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // FILE_ATTRIBUTE_REPARSE_POINT: a symlink, a junction, or another link.
    (meta.file_attributes() & 0x400) != 0
}

#[cfg(not(windows))]
fn is_reparse_meta(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

fn is_reparse_point(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|meta| is_reparse_meta(&meta))
        .unwrap_or(false)
}

/// Refuses a path that is a link, or passes through one on the way: what it points at is not
/// what the transfer would move. The parts that are not there yet are no links.
fn ensure_no_reparse(path: &Path) -> TransferResult<()> {
    let mut current = Some(path);
    while let Some(step) = current {
        if is_reparse_point(step) {
            return Err(failed(format!(
                "{} is, or passes through, a symlink or a junction",
                step.display()
            )));
        }
        current = step.parent();
    }
    Ok(())
}

// ============================ scanning ============================

/// Lists the files of the source, rejecting links and a target that already holds sounds.
/// An empty source is fine: the target may hold what it holds already, and nothing is
/// copied over it.
fn collect_files(source_root: &Path, target_root: &Path) -> TransferResult<Vec<FileToCopy>> {
    if target_root.exists() && !target_root.is_dir() {
        return Err(failed(format!("{} is not a folder", target_root.display())));
    }
    match std::fs::metadata(source_root) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(failed(format!("{} is not a folder", source_root.display()))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    }
    let mut files = Vec::new();
    collect_files_recursive(source_root, source_root, &mut files)?;
    // Sounds on both sides are not merged by itself: the user is told, and decides.
    if !files.is_empty() && target_is_filled(target_root)? {
        return Err(TransferError::ManualTransferRequired);
    }
    Ok(files)
}

/// Whether anything at all is in the folder, links included: a link of the target points
/// somewhere the transfer must not touch.
fn target_is_filled(directory: &Path) -> TransferResult<bool> {
    if !directory.is_dir() {
        return Ok(false);
    }
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let meta = std::fs::symlink_metadata(entry.path())?;
        if is_reparse_meta(&meta) || !meta.is_dir() || target_is_filled(&entry.path())? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn collect_files_recursive(
    base: &Path,
    current: &Path,
    files: &mut Vec<FileToCopy>,
) -> TransferResult<()> {
    for entry in std::fs::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        if is_reparse_meta(&meta) {
            return Err(failed(format!(
                "{} is a symlink or a junction, and is not moved",
                path.display()
            )));
        }
        if meta.is_dir() {
            collect_files_recursive(base, &path, files)?;
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(base)
                .map_err(|_| {
                    failed(format!(
                        "{} is not under {}",
                        path.display(),
                        base.display()
                    ))
                })?
                .to_path_buf();
            files.push(FileToCopy {
                rel,
                size: meta.len(),
            });
        }
    }
    Ok(())
}

// ============================ copying ============================

fn ensure_dir_created(dir: &Path, created: &mut Vec<PathBuf>) -> TransferResult<()> {
    if dir.exists() {
        if !dir.is_dir() {
            return Err(failed(format!("{} is not a folder", dir.display())));
        }
        return Ok(());
    }
    if let Some(parent) = dir.parent() {
        if !parent.exists() {
            ensure_dir_created(parent, created)?;
        }
    }
    std::fs::create_dir(dir)
        .map_err(|error| failed(format!("{} could not be created: {error}", dir.display())))?;
    created.push(dir.to_path_buf());
    Ok(())
}

/// Copies a file in chunks, saying how much each chunk added, and asks the disk to hold onto
/// what was written before it is said to be. Answers what was copied, and a hash of it.
fn copy_file_chunked(
    source: &Path,
    target: &Path,
    writer: &mut std::fs::File,
    mut on_chunk: impl FnMut(u64),
) -> TransferResult<(u64, u64)> {
    let mut reader = std::fs::File::open(source)
        .map_err(|error| failed(format!("{} could not be read: {error}", source.display())))?;
    let mut hasher = DefaultHasher::new();
    let mut buffer = vec![0u8; COPY_CHUNK_SIZE];
    let mut copied: u64 = 0;
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| failed(format!("{} could not be read: {error}", source.display())))?;
        if read == 0 {
            break;
        }
        hasher.write(&buffer[..read]);
        writer.write_all(&buffer[..read]).map_err(|error| {
            failed(format!(
                "{} could not be written: {error}",
                target.display()
            ))
        })?;
        copied += read as u64;
        on_chunk(read as u64);
    }
    writer.sync_all().map_err(|error| {
        failed(format!(
            "{} could not be flushed: {error}",
            target.display()
        ))
    })?;
    Ok((copied, hasher.finish()))
}

fn source_unchanged(path: &Path, expected_size: u64, expected_hash: u64) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() != expected_size {
        return false;
    }
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut hasher = DefaultHasher::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => hasher.write(&buffer[..read]),
            Err(_) => return false,
        }
    }
    hasher.finish() == expected_hash
}

/// Removes what this transfer created, deepest first, leaving everything that was there
/// before it came.
fn cleanup_created(files: &[PathBuf], dirs: &[PathBuf]) {
    for file in files.iter().rev() {
        let _ = std::fs::remove_file(file);
    }
    for dir in dirs.iter().rev() {
        let _ = std::fs::remove_dir(dir);
    }
}

/// Empties the folder from the bottom up, removing only what is empty already: what the user
/// kept there stays.
fn remove_empty_dirs_bottom_up(dir: &Path) {
    fn walk(directory: &Path) {
        if !directory.is_dir() {
            return;
        }
        if let Ok(entries) = std::fs::read_dir(directory) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path);
                }
            }
        }
        if let Ok(mut entries) = std::fs::read_dir(directory) {
            if entries.next().is_none() {
                let _ = std::fs::remove_dir(directory);
            }
        }
    }
    walk(dir);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn tmp_dir(label: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "soundhotkeys-transfer-{label}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_bytes(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, bytes).unwrap();
    }

    fn noop_progress(_phase: TransferPhase, _completed: u64, _total: u64) {}

    fn source_with_sounds(root: &Path) -> PathBuf {
        let source = root.join("sounds");
        write_bytes(&source.join("a.wav"), b"sound-a");
        write_bytes(&source.join("sub").join("b.wav"), b"sound-b");
        source
    }

    #[test]
    fn unrelated_folders_are_not_ancestors() {
        assert!(!is_ancestor_of(
            Path::new("C:/aaa"),
            Path::new("C:/bbb/child")
        ));
        assert!(is_ancestor_of(
            Path::new("C:/aaa"),
            Path::new("C:/aaa/child")
        ));
        // A name that only starts like another is not inside it.
        assert!(!is_ancestor_of(Path::new("C:/aaa"), Path::new("C:/aaab")));
    }

    #[test]
    fn plan_counts_the_bytes_of_every_file() {
        let root = tmp_dir("plan");
        let source = source_with_sounds(&root);
        let target = root.join("elsewhere");
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();

        let plan = build_transfer_plan(&source, &target, &config).unwrap();
        // a.wav(7) + b.wav(7)
        assert_eq!(plan.total_bytes, 14);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_source_is_an_empty_transfer() {
        let root = tmp_dir("missing");
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();

        let plan = build_transfer_plan(&root.join("gone"), &root.join("target"), &config).unwrap();
        assert_eq!(plan.total_bytes, 0);
        let mut persisted = false;
        execute_transfer(plan, &mut noop_progress, || {
            persisted = true;
            Ok(())
        })
        .unwrap();
        assert!(persisted);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_relative_target_is_rejected() {
        let root = tmp_dir("relative");
        let source = root.join("sounds");
        std::fs::create_dir_all(&source).unwrap();
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();

        let error =
            build_transfer_plan(&source, Path::new("relative/target"), &config).unwrap_err();
        assert!(
            error.to_string().contains("absolute"),
            "unexpected: {error}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_target_with_parent_traversal_is_rejected() {
        let root = tmp_dir("traversal");
        let source = root.join("sounds");
        std::fs::create_dir_all(&source).unwrap();
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();

        let error =
            build_transfer_plan(&source, &root.join("other/../target"), &config).unwrap_err();
        assert!(
            error.to_string().contains("traversal"),
            "unexpected: {error}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_same_target_and_nested_targets_are_rejected() {
        let root = tmp_dir("nested");
        let source = source_with_sounds(&root);
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();

        // The same folder twice.
        let error = build_transfer_plan(&source, &source, &config).unwrap_err();
        assert!(
            error.to_string().contains("nothing is moved"),
            "unexpected: {error}"
        );
        // Inside the source.
        let error = build_transfer_plan(&source, &source.join("inner"), &config).unwrap_err();
        assert!(
            error.to_string().contains("inside the source"),
            "unexpected: {error}"
        );
        // The source inside the target.
        let error = build_transfer_plan(&source, &root, &config).unwrap_err();
        assert!(
            error.to_string().contains("inside the target"),
            "unexpected: {error}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_configuration_folder_is_rejected_as_target() {
        let root = tmp_dir("config");
        let source = root.join("sounds");
        std::fs::create_dir_all(&source).unwrap();
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();

        // The configuration folder itself.
        let error = build_transfer_plan(&source, &config, &config).unwrap_err();
        assert!(
            error.to_string().contains("configuration"),
            "unexpected: {error}"
        );
        // A folder that holds the source holds the configuration folder as well, one way or
        // another: the nesting is what stops it first.
        let error = build_transfer_plan(&source, &root, &config).unwrap_err();
        assert!(
            error.to_string().contains("inside the target"),
            "unexpected: {error}"
        );
        // But a folder inside it is fine: the standard sounds folder lives there.
        build_transfer_plan(&source, &config.join("Sounds"), &config).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_target_is_rejected() {
        let root = tmp_dir("junction");
        let source = root.join("sounds");
        std::fs::create_dir_all(&source).unwrap();
        let real = root.join("real-target");
        std::fs::create_dir_all(&real).unwrap();
        let junction = root.join("junction-target");
        let created = std::process::Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                junction.to_str().unwrap(),
                real.to_str().unwrap(),
            ])
            .status()
            .map(|status| status.success())
            .unwrap_or(false);
        if !created {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();

        let error = build_transfer_plan(&source, &junction, &config).unwrap_err();
        assert!(
            error.to_string().contains("junction") || error.to_string().contains("symlink"),
            "unexpected: {error}"
        );

        let _ = std::fs::remove_dir(&junction);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_target_that_already_holds_sounds_is_a_conflict() {
        let root = tmp_dir("conflict");
        let source = source_with_sounds(&root);
        let target = root.join("target");
        write_bytes(&target.join("theirs.wav"), b"theirs");
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();

        let error = build_transfer_plan(&source, &target, &config).unwrap_err();
        assert!(matches!(error, TransferError::ManualTransferRequired));
        // Neither side was touched.
        assert_eq!(std::fs::read(target.join("theirs.wav")).unwrap(), b"theirs");
        assert_eq!(std::fs::read(source.join("a.wav")).unwrap(), b"sound-a");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn empty_folders_of_the_target_are_no_conflict() {
        let root = tmp_dir("empty-target");
        let source = source_with_sounds(&root);
        let target = root.join("target");
        std::fs::create_dir_all(target.join("an/empty/tree")).unwrap();
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();

        let plan = build_transfer_plan(&source, &target, &config).unwrap();
        execute_transfer(plan, &mut noop_progress, || Ok(())).unwrap();
        assert!(target.join("a.wav").is_file());
        assert!(target.join("sub").join("b.wav").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_transfer_copies_everything_and_cleans_up_the_source() {
        let root = tmp_dir("execute");
        let source = source_with_sounds(&root);
        let target = root.join("target");
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();

        let plan = build_transfer_plan(&source, &target, &config).unwrap();
        let mut persisted = false;
        execute_transfer(plan, &mut noop_progress, || {
            persisted = true;
            Ok(())
        })
        .unwrap();

        assert!(persisted);
        assert_eq!(std::fs::read(target.join("a.wav")).unwrap(), b"sound-a");
        assert_eq!(
            std::fs::read(target.join("sub").join("b.wav")).unwrap(),
            b"sound-b"
        );
        // What was moved is gone from the source, the folder of it with it.
        assert!(!source.join("a.wav").exists());
        assert!(!source.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_progress_says_the_real_bytes() {
        let root = tmp_dir("progress");
        let source = source_with_sounds(&root);
        let target = root.join("target");
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();

        let plan = build_transfer_plan(&source, &target, &config).unwrap();
        let total = plan.total_bytes;
        let mut events: Vec<(TransferPhase, u64, u64)> = Vec::new();
        execute_transfer(
            plan,
            &mut |phase, completed, total| events.push((phase, completed, total)),
            || Ok(()),
        )
        .unwrap();

        assert_eq!(events.first().unwrap().0, TransferPhase::Preparing);
        assert!(events
            .iter()
            .any(|(phase, _, _)| *phase == TransferPhase::Copying));
        assert!(events
            .iter()
            .any(|(phase, _, _)| *phase == TransferPhase::Finalizing));
        assert_eq!(
            events
                .iter()
                .map(|(_, completed, _)| *completed)
                .max()
                .unwrap(),
            total
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_failed_persist_rolls_the_copy_back_and_the_source_stays() {
        let root = tmp_dir("rollback");
        let source = source_with_sounds(&root);
        let target = root.join("target");
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();

        let plan = build_transfer_plan(&source, &target, &config).unwrap();
        let error = execute_transfer(plan, &mut noop_progress, || {
            Err("the settings could not be saved".to_owned())
        })
        .unwrap_err();
        assert!(
            error.to_string().contains("could not be saved"),
            "unexpected: {error}"
        );

        // What was created is gone; what was there before is as it was.
        assert!(!target.exists());
        assert_eq!(std::fs::read(source.join("a.wav")).unwrap(), b"sound-a");

        // And the next attempt goes through.
        let plan = build_transfer_plan(&source, &target, &config).unwrap();
        execute_transfer(plan, &mut noop_progress, || Ok(())).unwrap();
        assert!(target.join("a.wav").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_late_conflict_preserves_both_sides() {
        let root = tmp_dir("late-conflict");
        let source = source_with_sounds(&root);
        let target = root.join("target");
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();

        let plan = build_transfer_plan(&source, &target, &config).unwrap();
        write_bytes(&target.join("a.wav"), b"theirs");
        assert!(execute_transfer(plan, &mut noop_progress, || panic!("nothing is saved")).is_err());
        assert_eq!(std::fs::read(target.join("a.wav")).unwrap(), b"theirs");
        assert_eq!(std::fs::read(source.join("a.wav")).unwrap(), b"sound-a");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_changed_source_file_is_never_deleted() {
        let root = tmp_dir("changed-source");
        let source = root.join("sounds");
        write_bytes(&source.join("a.wav"), b"sound-a");
        let target = root.join("target");
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();

        let plan = build_transfer_plan(&source, &target, &config).unwrap();
        // The file changes while the profile is being saved, after it was copied.
        execute_transfer(plan, &mut noop_progress, || {
            std::fs::write(source.join("a.wav"), b"changed").unwrap();
            Ok(())
        })
        .unwrap();

        // The copy is what was copied; the source is what the change made of it.
        assert_eq!(std::fs::read(target.join("a.wav")).unwrap(), b"sound-a");
        assert_eq!(std::fs::read(source.join("a.wav")).unwrap(), b"changed");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_whole_of_the_folder_moves_whatever_the_files_are() {
        let root = tmp_dir("preserve");
        let source = root.join("sounds");
        write_bytes(&source.join("a.wav"), b"sound-a");
        write_bytes(&source.join("notes.txt"), b"they move too");
        let target = root.join("target");
        let config = root.join("config");
        std::fs::create_dir_all(&config).unwrap();

        let plan = build_transfer_plan(&source, &target, &config).unwrap();
        execute_transfer(plan, &mut noop_progress, || Ok(())).unwrap();

        // The folder of the sounds is the application's own: everything in it moves, and the
        // folder goes away with the last of it.
        assert_eq!(
            std::fs::read(target.join("notes.txt")).unwrap(),
            b"they move too"
        );
        assert!(
            !source.exists(),
            "the folder is gone once nothing is left in it"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
