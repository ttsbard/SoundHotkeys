use ms_library::storage::{PLAYBACK_STATE_FILE, SETTINGS_FILE, SOUNDBOARDS_FILE};
use serde_json::Value;
use std::{fs, io, path::Path};

const LEGACY: &str = "MegaSoundboard";

// Publish only a complete profile. Never replay pending file deletions from another installation.
pub fn migrate(root: &Path, target: &Path) -> io::Result<()> {
    let old = root.join(LEGACY);
    if target.try_exists()? || !old.try_exists()? {
        return Ok(());
    }
    let stage = tempfile::Builder::new()
        .prefix(".soundhotkeys-")
        .tempdir_in(root)?;
    let sounds = old.join("Sounds");
    if sounds.try_exists()? && !sounds.symlink_metadata()?.file_type().is_symlink() {
        copy_tree(&sounds, &stage.path().join("sounds"))?;
    }
    for name in [SETTINGS_FILE, SOUNDBOARDS_FILE, PLAYBACK_STATE_FILE] {
        let file = old.join(name);
        if !file.try_exists()? {
            continue;
        }
        let mut bytes = fs::read(file)?;
        // Leave malformed files to the normal profile recovery UI.
        if let Ok(mut data) = serde_json::from_slice::<Value>(&bytes) {
            relocate(&mut data, &old, target, stage.path());
            bytes = serde_json::to_vec_pretty(&data)?;
        }
        fs::write(stage.path().join(name), bytes)?;
    }
    fs::rename(stage.path(), target)?;
    let _ = stage.keep();
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir(to)?;
    for item in fs::read_dir(from)? {
        let entry = item?;
        let dest = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_tree(&entry.path(), &dest)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), dest)?;
        }
    }
    Ok(())
}

fn relocate(data: &mut Value, old: &Path, new: &Path, staged: &Path) {
    match data {
        Value::Array(items) => {
            for item in items {
                relocate(item, old, new, staged);
            }
        }
        Value::Object(fields) => {
            for (key, value) in fields {
                if matches!(
                    key.as_str(),
                    "path" | "url" | "linkedFolder" | "soundsLocation"
                ) {
                    if let Value::String(path) = value {
                        if let Ok(rest) = Path::new(path).strip_prefix(old) {
                            if let Ok(relative) = rest.strip_prefix("Sounds") {
                                let mut dest = std::path::PathBuf::from("sounds");
                                dest.extend(relative.components());
                                if staged.join(&dest).exists() || !old.join(rest).exists() {
                                    *path = new.join(dest).to_string_lossy().into_owned();
                                }
                            }
                        }
                    }
                } else {
                    relocate(value, old, new, staged);
                }
            }
        }
        _ => {}
    }
}

// Opening an existing file on Windows preserves its old spelling. Rename the
// directory entry before opening the log or reading the profile.
pub fn normalize_names(profile: &Path) -> io::Result<()> {
    fn normalize(dir: &Path, names: &[&str]) -> io::Result<()> {
        if !dir.try_exists()? {
            return Ok(());
        }
        let entries = fs::read_dir(dir)?
            .map(|entry| entry.map(|e| e.file_name()))
            .collect::<io::Result<Vec<_>>>()?;
        for &name in names {
            let mut matching = entries
                .iter()
                .filter(|n| n.eq_ignore_ascii_case(std::ffi::OsStr::new(name)));
            if let Some(actual) = matching.next() {
                if matching.next().is_some() {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!("Ambiguous profile entry: {name}"),
                    ));
                }
                if actual != name {
                    fs::rename(dir.join(actual), dir.join(name))?;
                }
            }
        }
        Ok(())
    }
    normalize(
        profile,
        &[
            "logs",
            "sounds",
            PLAYBACK_STATE_FILE,
            SETTINGS_FILE,
            SOUNDBOARDS_FILE,
        ],
    )?;
    normalize(&profile.join("logs"), &["SoundHotkeys.log"])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_copy_can_be_retried() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let old = root.join(LEGACY);
        let new = ms_library::storage::Storage::new(root);
        fs::create_dir_all(old.join(SETTINGS_FILE))?;
        assert!(migrate(root, new.dir()).is_err());
        assert!(!new.dir().exists());
        fs::remove_dir(old.join(SETTINGS_FILE))?;
        let settings = serde_json::json!({"soundsLocation":old.join("Sounds")});
        fs::write(old.join(SETTINGS_FILE), settings.to_string())?;
        fs::write(old.join(PLAYBACK_STATE_FILE), b"{}")?;
        migrate(root, new.dir())?;
        let copied: Value = serde_json::from_slice(&fs::read(new.dir().join(SETTINGS_FILE))?)?;
        assert_eq!(
            copied["soundsLocation"],
            serde_json::json!(new.dir().join("sounds"))
        );
        assert!(new.dir().join(PLAYBACK_STATE_FILE).is_file());
        Ok(())
    }

    #[test]
    fn normalizes_existing_entries_without_touching_backups() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        fs::create_dir(root.join("Logs"))?;
        fs::create_dir(root.join("Sounds"))?;
        fs::write(root.join("Logs/soundHotkeys.log"), b"log")?;
        fs::write(root.join("Sounds/a.wav"), b"clip")?;
        fs::write(root.join("PlaybackState.json"), b"{}")?;
        fs::write(root.join("PlaybackState.json.pre-migration.bak"), b"backup")?;
        normalize_names(root)?;
        normalize_names(root)?;
        for path in [
            "logs",
            "sounds",
            "logs/SoundHotkeys.log",
            "playbackState.json",
            "PlaybackState.json.pre-migration.bak",
        ] {
            let file = root.join(path);
            assert!(fs::read_dir(file.parent().unwrap())?
                .any(|e| e.unwrap().file_name() == file.file_name().unwrap()));
        }
        assert_eq!(fs::read(root.join("sounds/a.wav"))?, b"clip");
        assert_eq!(fs::read(root.join("logs/SoundHotkeys.log"))?, b"log");
        Ok(())
    }

    #[test]
    fn copies_once_and_relocates_only_local_audio() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let old = root.join(LEGACY);
        let new = ms_library::storage::Storage::new(root);
        migrate(root, new.dir())?;
        assert!(!new.dir().exists());
        fs::create_dir_all(old.join("Sounds/sub"))?;
        let audio = old.join("Sounds/sub/a.wav");
        fs::write(&audio, b"audio")?;
        let data = serde_json::json!([{"path":audio},{"url":"D:/other.wav"}]);
        fs::write(old.join(SOUNDBOARDS_FILE), data.to_string())?;
        migrate(root, new.dir())?;
        let copied: Value = serde_json::from_slice(&fs::read(new.dir().join(SOUNDBOARDS_FILE))?)?;
        let dest = new.dir().join("sounds").join("sub").join("a.wav");
        assert_eq!(copied[0]["path"], serde_json::json!(dest));
        assert_eq!(copied[1], data[1]);
        assert_eq!(fs::read(dest)?, fs::read(audio)?);
        fs::write(new.dir().join(SOUNDBOARDS_FILE), "changed")?;
        migrate(root, new.dir())?;
        assert_eq!(
            fs::read_to_string(new.dir().join(SOUNDBOARDS_FILE))?,
            "changed"
        );
        Ok(())
    }
}
