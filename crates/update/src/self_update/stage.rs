//! Prepares a second copy of a supported Windows release before the current editor exits.

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use winsafe::co;

use super::{AuthenticodePublisher, helper};
use crate::detect::windows::executable_version;
use crate::http::sha256_file;
use crate::{App, Asset, Http, JobPhase, Os, PackageKind, Platform, Release, Stop, Version, install, is_newer, parse_version, pick_asset, portable};

const MAX_ARCHIVE_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// A checked portable release in an isolated temporary directory. The directory lives while
/// this value is held. Its paths must be revalidated if the caller moves or persists them.
pub struct StagedWindowsPortable {
    staging: tempfile::TempDir,
    archive: PathBuf,
    archive_bytes: u64,
    executable: PathBuf,
    version: Version,
    package_sha256: String,
    executable_sha256: String,
}

impl StagedWindowsPortable {
    /// The directory containing the ZIP and its extracted payload.
    pub fn directory(&self) -> &Path {
        self.staging.path()
    }

    /// The complete ZIP checked against the release.
    pub fn archive(&self) -> &Path {
        &self.archive
    }

    /// The verified ZIP's published length in bytes.
    pub fn archive_bytes(&self) -> u64 {
        self.archive_bytes
    }

    /// The entry executable whose publisher, version and hash were checked during preparation.
    pub fn executable(&self) -> &Path {
        &self.executable
    }

    /// The release version also observed on that executable.
    pub fn version(&self) -> &Version {
        &self.version
    }

    /// The published SHA-256 of the verified ZIP, in lowercase hexadecimal.
    pub fn package_sha256(&self) -> &str {
        &self.package_sha256
    }

    /// The SHA-256 of the verified entry executable, in lowercase hexadecimal.
    pub fn executable_sha256(&self) -> &str {
        &self.executable_sha256
    }

    /// Hand the staging directory's lifetime to the caller for durable recovery.
    pub fn keep(self) -> PathBuf {
        self.staging.keep()
    }
}

/// Prepare a newer stable portable release beside the running app. This verifies its published
/// archive digest, the entry version and the publisher of executable files. The caller supplies
/// an existing, app-owned private staging parent and holds the result while it uses the files.
/// This operation only prepares files. It leaves launch, ownership and installation to the caller.
pub fn stage_windows_portable(
    app: &App,
    release: &Release,
    http: &Http,
    private_parent: &Path,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
) -> Result<StagedWindowsPortable, String> {
    stop.check()?;
    let running = std::env::current_exe().map_err(|error| error.to_string())?;
    helper::own_executable(app, &running)?;
    let running_version = executable_version(&running).ok_or("this program has no readable product version")?;
    let platform = Platform::current().ok_or("this platform cannot stage a portable update")?;
    let (version, asset) = stable_asset(app, release, platform, &running_version)?;
    let publisher = AuthenticodePublisher::verify(&running)?;

    portable::validate_owned_directory(private_parent, private_parent)?;
    let staging = tempfile::Builder::new().prefix(".preparing-").tempdir_in(private_parent).map_err(|error| error.to_string())?;
    let archive = staging.path().join("release.zip");
    let package_sha256 = install::download_to(release, asset, &archive, http, stop, phase)?;
    stop.check()?;
    let pinned_archive = open_pinned_file(&archive)?;
    if pinned_archive.metadata().map_err(|error| error.to_string())?.len() != asset.size || sha256_file(&archive)? != package_sha256 {
        return Err("the staged archive differs from the verified release".into());
    }
    stop.check()?;

    let executable = portable::extract_staged(&archive, &staging.path().join("payload"), app, &|file| {
        stop.check()?;
        verify_portable_file(file, &publisher)
    })?;
    drop(pinned_archive);
    let pinned_executable = open_pinned_file(&executable)?;
    if executable_version(&executable).as_ref() != Some(version) {
        return Err("the staged executable version differs from the release".into());
    }
    verify_portable_file(&executable, &publisher)?;
    let executable_sha256 = sha256_file(&executable)?;
    drop(pinned_executable);
    stop.check()?;

    Ok(StagedWindowsPortable { staging, archive, archive_bytes: asset.size, executable, version: version.clone(), package_sha256, executable_sha256 })
}

fn open_pinned_file(path: &Path) -> Result<File, String> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(co::FILE_SHARE::READ.raw())
        .custom_flags(co::FILE_FLAG::OPEN_REPARSE_POINT.raw())
        .open(path)
        .map_err(|error| error.to_string())?;
    let meta = file.metadata().map_err(|error| error.to_string())?;
    if !meta.is_file() || meta.file_attributes() & co::FILE_ATTRIBUTE::REPARSE_POINT.raw() != 0 {
        return Err("the staged artifact must be an ordinary file".into());
    }
    Ok(file)
}

fn stable_asset<'a>(app: &App, release: &'a Release, platform: Platform, running: &Version) -> Result<(&'a Version, &'a Asset), String> {
    let version = release.version.as_ref().ok_or("the release has no version")?;
    if platform.os != Os::Windows
        || release.prerelease
        || !version.pre.is_empty()
        || !running.pre.is_empty()
        || !is_newer(version, running)
        || parse_version(&release.tag).as_ref() != Some(version)
        || (!release.repo.is_empty() && !release.repo.eq_ignore_ascii_case(app.repo))
    {
        return Err("the release is not a newer stable Windows update for this app".into());
    }
    let stems: Vec<_> = app.stems().collect();
    let (asset, _) = pick_asset(release, &stems, platform, &[PackageKind::PortableZip]).ok_or("the release has no matching portable ZIP")?;
    if !(1..=MAX_ARCHIVE_BYTES).contains(&asset.size) {
        return Err("the portable ZIP has no supported published size".into());
    }
    install::bind_artifact_version(app, release, asset)?;
    install::check_download_link(app, release, asset)?;
    Ok((version, asset))
}

fn verify_portable_file(file: &Path, publisher: &AuthenticodePublisher) -> Result<(), String> {
    let mut handle = File::open(file).map_err(|error| error.to_string())?;
    let mut magic = [0; 2];
    let is_pe = match handle.read_exact(&mut magic) {
        Ok(()) => magic == *b"MZ",
        Err(error) if error.kind() == ErrorKind::UnexpectedEof => false,
        Err(error) => return Err(error.to_string()),
    };
    let executable_extension = file.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("dll"));
    if (is_pe || executable_extension) && &AuthenticodePublisher::verify(file)? != publisher {
        return Err(format!("{} is signed by a different publisher", file.display()));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::Arch;
    use craft_ui::testing::trial;

    #[trial]
    fn selecting_a_staged_release_checks_the_app_and_version_before_download() {
        let running = Version::new(1, 0, 0);
        let platform = Platform { os: Os::Windows, arch: Arch::X64 };
        for app in [App::new("editor", "Editor", "Edit", "example/editor"), App::new("writer", "Writer", "Write", "example/writer")] {
            let tag = "v1.1.0";
            let name = format!("{}-1.1.0-windows-x64-portable.zip", app.id);
            let mut release = Release {
                tag: tag.into(),
                version: parse_version(tag),
                repo: app.repo.into(),
                assets: vec![Asset { url: format!("https://github.com/{}/releases/download/{tag}/{name}", app.repo), name, size: 100, sha256: None }],
                ..Release::default()
            };
            assert!(stable_asset(&app, &release, platform, &running).is_ok());
            assert!(stable_asset(&app, &release, platform, &Version::new(1, 1, 0)).is_err());
            release.repo = "example/other".into();
            assert!(stable_asset(&app, &release, platform, &running).is_err());
            release.repo = app.repo.into();
            let asset = &mut release.assets[0];
            asset.name = asset.name.replace("1.1.0", "1.0.0");
            asset.url = format!("https://github.com/{}/releases/download/{tag}/{}", app.repo, asset.name);
            assert!(stable_asset(&app, &release, platform, &running).is_err());
        }
    }
}
