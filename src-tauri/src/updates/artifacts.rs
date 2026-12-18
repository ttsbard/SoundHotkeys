//! Select, download and verify the NSIS installer and its detached signature
//! from one release.
//!
//! The installer is streamed into a unique directory of the system temp
//! folder (`std::env::temp_dir`), the one the launch runs from later. Nothing
//! of it survives a failure: the staging is owned by a guard whose `Drop`
//! deletes the file and its directory, so a cancel — which drops the download
//! future mid-flight — and every error path clean up after themselves with no
//! extra code on the caller's side. A verified installer is returned with its
//! bytes, which the signature was checked against, and keeps its file for the
//! launch ([`super::launch`]).

use std::path::PathBuf;
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
use serde::Deserialize;

use super::install::InstallErrorKind;
use super::{parse_version, GitHubRelease};

const RELEASE_DOWNLOADS: &str = "https://github.com/ttsbard/SoundHotkeys/releases/download";
const MAX_SIGNATURE_BYTES: usize = 16 * 1024;
const MAX_INSTALLER_BYTES: usize = 512 * 1024 * 1024;

/// One downloadable file of a release.
#[derive(Debug, Deserialize)]
pub(super) struct ReleaseAsset {
    name: String,
    browser_download_url: String,
}

/// The installer of a release with its signature, downloaded and verified.
/// `path` is the staged file in the system temp folder, `bytes` are the very
/// bytes the signature was verified against.
pub(super) struct StagedInstaller {
    pub(super) path: PathBuf,
    pub(super) bytes: Vec<u8>,
}

impl GitHubRelease {
    /// The NSIS installer of this release with its detached signature. Both
    /// must be announced by the release itself, and the download URL of the
    /// signature must belong to the same tag as the installer: a release
    /// whose assets were assembled by hand offers nothing here.
    pub(super) fn signed_installer(&self) -> Option<SignedInstaller<'_>> {
        let tag = self.tag_name.as_deref()?;
        let version = parse_version(tag)?;
        let setup = format!("SoundHotkeys_{version}_x64-setup.exe");
        Some(SignedInstaller {
            setup: self.asset(tag, &setup)?,
            signature: self.asset(tag, &format!("{setup}.sig"))?,
        })
    }

    fn asset(&self, tag: &str, name: &str) -> Option<&ReleaseAsset> {
        let url = format!("{RELEASE_DOWNLOADS}/{tag}/{name}");
        self.assets
            .iter()
            .find(|asset| asset.name == name && asset.browser_download_url == url)
    }
}

pub(super) struct SignedInstaller<'a> {
    setup: &'a ReleaseAsset,
    signature: &'a ReleaseAsset,
}

impl SignedInstaller<'_> {
    /// Download the signature and the installer, verify the installer
    /// against the signature and the configured public key, and leave the
    /// installer staged in the system temp folder. The staging is cleaned up
    /// on every failure, a cancel included: the guard below.
    pub(super) async fn download(
        &self,
        encoded_key: &str,
        progress: impl Fn(u64, Option<u64>) + Send,
    ) -> Result<StagedInstaller, InstallErrorKind> {
        let client = reqwest::Client::builder()
            .https_only(true)
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(30))
            .timeout(Duration::from_secs(300))
            .user_agent(format!("SoundHotkeys/{}", super::current_version()))
            .build()
            .map_err(|_| InstallErrorKind::Network)?;
        let signature = download(&client, self.signature, MAX_SIGNATURE_BYTES, |_, _| {}).await?;
        let signature =
            decode_text(std::str::from_utf8(&signature).map_err(|_| InstallErrorKind::Signature)?)?;
        let signature = Signature::decode(&signature).map_err(|_| InstallErrorKind::Signature)?;
        let key = PublicKey::decode(&decode_text(encoded_key)?)
            .map_err(|_| InstallErrorKind::Signature)?;
        let expected_name = self.setup.name.clone();

        // The staging: a unique directory of the system temp folder, the file
        // named exactly as the release announces it — the name the signature
        // authenticates. The guard owns the staged path until the download
        // returns it: a dropped future (a cancel) or any error on the way
        // deletes the file and its directory.
        let dir = std::env::temp_dir().join(format!(
            "soundhotkeys-{}-updater-{}",
            parse_version_of(&expected_name),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir(&dir).map_err(|_| InstallErrorKind::Filesystem)?;
        let path = dir.join(&expected_name);
        let mut guard = StageGuard { path: path.clone() };

        let bytes =
            download_to_file(&client, self.setup, MAX_INSTALLER_BYTES, &path, progress).await?;
        // The verification is CPU work over the whole installer; it stays off
        // the async workers.
        let verified = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, InstallErrorKind> {
            key.verify(&bytes, &signature, true)
                .map_err(|_| InstallErrorKind::Signature)?;
            verify_signed_filename(signature.trusted_comment(), &expected_name)?;
            Ok(bytes)
        })
        .await
        .map_err(|_| InstallErrorKind::Signature)??;

        // Verified: the file belongs to the caller now, to be launched or
        // discarded by it.
        guard.disarm();
        Ok(StagedInstaller {
            path,
            bytes: verified,
        })
    }
}

/// The version inside an installer name: `SoundHotkeys_1.9.0_x64-setup.exe`
/// names `1.9.0`. The staging directory says it only for the eye.
fn parse_version_of(installer_name: &str) -> String {
    installer_name
        .rsplit_once("_x64-setup")
        .and_then(|(head, _)| head.rsplit('_').next())
        .unwrap_or("unknown")
        .to_owned()
}

/// Owns a staged installer file until it is handed over: `Drop` deletes the
/// file and its staging directory. This is the cleanup a cancel relies on —
/// the download future dropped mid-flight never runs a line of its own, but
/// the guard still drops.
struct StageGuard {
    path: PathBuf,
}

impl StageGuard {
    /// Hand the staging over to the caller: it decides between keeping it
    /// (the launch) and discarding it (a failed launch).
    fn disarm(&mut self) {
        self.path = PathBuf::new();
    }
}

impl Drop for StageGuard {
    fn drop(&mut self) {
        if !self.path.as_os_str().is_empty() {
            super::launch::discard_staged_installer(&self.path);
        }
    }
}

fn decode_text(encoded: &str) -> Result<String, InstallErrorKind> {
    let decoded = STANDARD
        .decode(encoded.trim())
        .map_err(|_| InstallErrorKind::Signature)?;
    String::from_utf8(decoded).map_err(|_| InstallErrorKind::Signature)
}

fn verify_signed_filename(comment: &str, expected: &str) -> Result<(), InstallErrorKind> {
    // The Tauri signer authenticates the filename, including the version.
    // Renaming a valid older installer and signature must still fail.
    let signed_name = comment
        .split('\t')
        .find_map(|field| field.strip_prefix("file:"));
    if signed_name != Some(expected) {
        return Err(InstallErrorKind::Signature);
    }
    Ok(())
}

async fn download(
    client: &reqwest::Client,
    asset: &ReleaseAsset,
    limit: usize,
    progress: impl Fn(u64, Option<u64>),
) -> Result<Vec<u8>, InstallErrorKind> {
    let mut response = client
        .get(&asset.browser_download_url)
        .send()
        .await
        .map_err(|_| InstallErrorKind::Network)?;
    match response.status() {
        reqwest::StatusCode::NOT_FOUND => return Err(InstallErrorKind::NotFound),
        status if !status.is_success() => return Err(InstallErrorKind::Network),
        _ => {}
    }
    let total = response.content_length();
    if total.is_some_and(|size| size > limit as u64) {
        return Err(InstallErrorKind::Network);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| InstallErrorKind::Network)?
    {
        if chunk.len() > limit - bytes.len() {
            return Err(InstallErrorKind::Network);
        }
        bytes.extend_from_slice(&chunk);
        progress(bytes.len() as u64, total);
    }
    Ok(bytes)
}

/// Stream one asset into `path` while collecting the very bytes, so the
/// signature is verified against what was written and the file needs no
/// second read. Every chunk is written at once: what landed on the disk is
/// what the guard deletes on the way out.
async fn download_to_file(
    client: &reqwest::Client,
    asset: &ReleaseAsset,
    limit: usize,
    path: &std::path::Path,
    progress: impl Fn(u64, Option<u64>),
) -> Result<Vec<u8>, InstallErrorKind> {
    use tokio::io::AsyncWriteExt;

    let mut response = client
        .get(&asset.browser_download_url)
        .send()
        .await
        .map_err(|_| InstallErrorKind::Network)?;
    match response.status() {
        reqwest::StatusCode::NOT_FOUND => return Err(InstallErrorKind::NotFound),
        status if !status.is_success() => return Err(InstallErrorKind::Network),
        _ => {}
    }
    let total = response.content_length();
    if total.is_some_and(|size| size > limit as u64) {
        return Err(InstallErrorKind::Network);
    }
    let mut file = tokio::fs::File::create(path)
        .await
        .map_err(|_| InstallErrorKind::Filesystem)?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| InstallErrorKind::Network)?
    {
        if chunk.len() > limit - bytes.len() {
            return Err(InstallErrorKind::Network);
        }
        file.write_all(&chunk)
            .await
            .map_err(|_| InstallErrorKind::Filesystem)?;
        bytes.extend_from_slice(&chunk);
        progress(bytes.len() as u64, total);
    }
    file.flush()
        .await
        .map_err(|_| InstallErrorKind::Filesystem)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_signature_and_setup_from_the_same_release() {
        let release: GitHubRelease = serde_json::from_value(serde_json::json!({
            "tag_name": "v1.8.1",
            "assets": [
                {"name": "SoundHotkeys_1.8.1_x64-setup.exe", "browser_download_url":
                    "https://github.com/ttsbard/SoundHotkeys/releases/download/v1.8.1/SoundHotkeys_1.8.1_x64-setup.exe"},
                {"name": "SoundHotkeys_1.8.1_x64-setup.exe.sig", "browser_download_url":
                    "https://github.com/ttsbard/SoundHotkeys/releases/download/v1.8.1/SoundHotkeys_1.8.1_x64-setup.exe.sig"}
            ]
        }))
        .unwrap();
        assert!(release.signed_installer().is_some());
        let mut release = release;
        release.assets[1].browser_download_url = release.assets[1]
            .browser_download_url
            .replace("v1.8.1", "v1.8.0");
        assert!(release.signed_installer().is_none());
        release.assets.pop();
        assert!(release.signed_installer().is_none());
    }

    #[test]
    fn signed_filename_must_match_the_announced_asset() {
        let comment = "timestamp:1794946505\tfile:SoundHotkeys_1.8.1_x64-setup.exe";
        assert!(verify_signed_filename(comment, "SoundHotkeys_1.8.1_x64-setup.exe").is_ok());
        assert!(verify_signed_filename(comment, "SoundHotkeys_1.8.2_x64-setup.exe").is_err());
        assert!(
            verify_signed_filename("timestamp:1794946505", "SoundHotkeys_1.8.1_x64-setup.exe")
                .is_err()
        );
    }

    #[test]
    fn the_version_of_an_installer_name_is_what_the_directory_says() {
        assert_eq!(
            parse_version_of("SoundHotkeys_1.8.1_x64-setup.exe"),
            "1.8.1"
        );
        assert_eq!(parse_version_of("odd-name.exe"), "unknown");
    }

    /// The guard deletes the staged file and its directory; disarmed, it
    /// leaves both alone. This is the cleanup every failure and cancel path
    /// relies on.
    #[test]
    fn the_stage_guard_cleans_up_and_disarms() {
        let dir = std::env::temp_dir().join(format!(
            "soundhotkeys-stage-guard-test-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("SoundHotkeys_0.0.0_x64-setup.exe");
        std::fs::write(&path, b"installer").unwrap();

        let mut guard = StageGuard { path: path.clone() };
        guard.disarm();
        drop(guard);
        assert!(path.is_file(), "a disarmed guard leaves the staging alone");

        {
            let _guard = StageGuard { path: path.clone() };
        }
        assert!(!path.exists(), "the staged file is deleted");
        assert!(!dir.exists(), "the staging directory is deleted");
    }
}
