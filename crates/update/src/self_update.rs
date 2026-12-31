//! ArtCraft Launcher updating itself.
//!
//! The new version is downloaded and verified like any Craft App, then swapped in the way this
//! copy was installed. A small helper process waits for this launcher to exit, finishes anything
//! that can't happen while it runs (Windows locks a running exe), and starts the new one. The
//! launcher has to exit first anyway: it holds the single-instance lock, and a new copy started
//! while it runs would only ask it to show its window. A macOS bundle, an AppImage or a Linux
//! standalone copy that can't be replaced gets the download link.
//!
//! | Installed as | Swap |
//! |---|---|
//! | macOS `.app` | copy the new bundle from the DMG over this one (fine while running), reopen it |
//! | Windows MSI (any folder, for one account or everyone) | after exit, run the new MSI in the copy's own context (everyone asks for permission), then start the exe it registers |
//! | Windows portable zip | after exit, unzip over this folder (settings in `ArtCraftLauncherData` stay) |
//! | Linux AppImage | rename the new AppImage over this one (fine while running), start it |
//! | Linux `.deb` / `.rpm` | the system package manager, with the password prompt; then restart |
//! | Linux Flatpak | reinstall the bundle on the same installation (per-user, or system-wide through `pkexec`); then restart |
//!
//! Anything else (FreeBSD, a development build, an unsigned Windows copy) gets the download link
//! instead.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::PackageKind;
use crate::app::App;
use crate::platform::{Platform, pick_asset};
use crate::protocol::JobPhase;
use crate::release::{Asset, Release};
use crate::version::{self, Version};
#[cfg(target_os = "macos")]
use crate::{InstallSource, Installed};

use crate::http::{Http, Stop};
use crate::install::{self, Job};
use crate::paths::Paths;
use crate::process;

/// How this running launcher was installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Install {
    /// The `ArtCraft Launcher.app` bundle.
    MacApp(PathBuf),
    /// The per-user Windows Installer package; the exe.
    Msi(PathBuf),
    /// The Windows portable zip; the exe (with `portable.txt` beside it).
    Portable(PathBuf),
    /// The AppImage file.
    AppImage(PathBuf),
    /// A Debian or RPM package; the binary.
    Package(PackageKind, PathBuf),
    /// A Flatpak application.
    Flatpak,
    /// A standalone executable or unpacked tree.
    Standalone(PathBuf),
}

impl Install {
    fn kind(&self) -> PackageKind {
        match self {
            Self::MacApp(_) => PackageKind::Dmg,
            Self::Msi(_) => PackageKind::Msi,
            Self::Portable(_) => PackageKind::PortableZip,
            Self::AppImage(_) => PackageKind::AppImage,
            Self::Package(kind, _) => *kind,
            Self::Flatpak => PackageKind::Flatpak,
            Self::Standalone(_) => {
                #[cfg(windows)]
                {
                    PackageKind::PortableZip
                }
                #[cfg(not(windows))]
                {
                    PackageKind::TarGz
                }
            }
        }
    }
}

mod detect;
mod helper;
#[cfg(unix)]
mod relaunch;
mod replace;

#[cfg(target_os = "linux")]
use detect::{FlatpakLevel, flatpak_level};
#[cfg(not(windows))]
use helper::record_done;
#[cfg(windows)]
use helper::{msi_finish, portable_finish, windows_check_download, windows_helper, windows_precheck};
#[cfg(unix)]
use relaunch::relaunch_after_exit;
#[cfg(target_os = "linux")]
use relaunch::relaunch_flatpak_after_exit;
#[cfg(target_os = "linux")]
use replace::replace_appimage;
#[cfg(unix)]
use replace::replace_standalone;
use replace::unmark_unless_scheduled;
#[cfg(not(windows))]
use replace::{after_install, keep_download, mark_installed};

pub use detect::{DEV_VAR, PRETEND_VAR, current, current_version, is_self_updating, just_updated_to, release_installs};
#[cfg(feature = "ui")]
pub(crate) use helper::record_failure;
pub use helper::{FINISH_FLAG, Outcome, finish, take_failure, take_outcome};

/// Downloads `release` for `platform`, puts it in place and starts the helper that relaunches
/// it once this process has exited. On success the caller must quit promptly. `last` is called
/// once the download is ready and returns when the app may replace itself and restart.
#[allow(clippy::too_many_arguments)]
pub fn update(
    app: &App,
    install: &Install,
    release: &Release,
    platform: Platform,
    http: &Http,
    paths: &Paths,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
    last: &dyn Fn() -> Result<(), String>,
    running_version: Option<&str>,
) -> Result<(), String> {
    prepare_update(app, install, release, platform, http, paths, stop, phase, last, running_version)?.start()
}

/// What remains of an update after [`prepare_update`]: starting the helper, which waits for this
/// process to exit. On Windows the helper then installs the update and starts the new version;
/// on macOS and Linux the update is already in place and the helper starts the new version.
#[must_use = "the update only installs or restarts once the restart is started"]
pub struct Restart {
    helper: Option<Box<dyn FnOnce() -> Result<(), String> + Send>>,
}

impl Restart {
    /// Nothing is left to start.
    #[cfg_attr(not(all(test, feature = "ui")), allow(dead_code))]
    pub(crate) fn scheduled() -> Self {
        Self { helper: None }
    }

    /// `start` runs when the app closes.
    #[cfg_attr(not(any(windows, unix, test)), allow(dead_code))]
    pub(crate) fn later(start: impl FnOnce() -> Result<(), String> + Send + 'static) -> Self {
        Self { helper: Some(Box::new(start)) }
    }

    /// Starts the helper. Call it when the app's exit is certain: the helper waits only a minute
    /// for the app to exit. On Windows it installs nothing when the app is still running after
    /// that; on macOS and Linux the Flatpak helper starts nothing then, and the other helpers
    /// start the new version anyway.
    pub fn start(self) -> Result<(), String> {
        self.helper.map_or(Ok(()), |start| start())
    }
}

impl std::fmt::Debug for Restart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Restart").field("pending", &self.helper.is_some()).finish()
    }
}

/// Options for an explicitly opted-in background update. Other platforms keep their existing
/// installation behaviour; permission prompts are never suppressed.
#[derive(Clone, Copy, Debug, Default)]
pub struct UpdateOptions {
    /// Hide progress for a per-user Windows MSI. Machine installs retain their permission UI.
    pub quiet_msi: bool,
}

/// [`update`] without starting the helper: start the returned [`Restart`] when exit is certain.
/// On macOS and Linux the update is already in place when this returns.
#[allow(clippy::too_many_arguments)]
pub fn prepare_update(
    app: &App,
    install: &Install,
    release: &Release,
    platform: Platform,
    http: &Http,
    paths: &Paths,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
    last: &dyn Fn() -> Result<(), String>,
    running_version: Option<&str>,
) -> Result<Restart, String> {
    prepare_update_with_options(app, install, release, platform, http, paths, stop, phase, last, running_version, UpdateOptions::default())
}

/// Tries an update without installing it: makes the checks [`prepare_update`] makes up to the end
/// of the download, downloads the release's file and verifies it. The installed app, the update
/// records and a download kept for a real update are left alone, and the file this downloads is
/// deleted before it returns.
///
/// `Ok` means a real update would get as far as installing the file. Nothing after that is tried:
/// not unpacking it, a permission prompt, or whether the app's folder can be written to. `paths`
/// must be the app's own folders, as for a real update: Windows refuses others.
#[allow(clippy::too_many_arguments)]
pub fn dry_run_update(
    app: &App,
    install: &Install,
    release: &Release,
    platform: Platform,
    http: &Http,
    paths: &Paths,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
    running_version: Option<&str>,
) -> Result<(), String> {
    let asset = checked_asset(app, install, release, platform, paths, running_version)?;
    if !can_replace(install) {
        return Err(cannot_update_itself(app));
    }
    // Its own folder, so a download a real update keeps or resumes is neither used nor removed.
    let folder = || -> std::io::Result<tempfile::TempDir> {
        std::fs::create_dir_all(&paths.cache)?;
        tempfile::Builder::new().prefix("update-dry-run-").tempdir_in(&paths.cache)
    };
    let folder = folder().map_err(|e| format!("couldn't create a folder in {} ({e})", paths.cache.display()))?;
    let scratch = Paths::under(folder.path());
    let mut job = Job { http, paths: &scratch, stop, phase, install_locations: &Default::default(), replace: false };
    let file = install::download(release, &asset, &mut job)?;
    #[cfg(windows)]
    windows_check_download(app, install, &file)?;
    #[cfg(not(windows))]
    let _ = file;
    folder.close().map_err(|e| format!("couldn't remove the downloaded file ({e})"))
}

/// The file of `release` that updates `install`, after every check that comes before the download.
fn checked_asset(
    app: &App,
    install: &Install,
    release: &Release,
    platform: Platform,
    paths: &Paths,
    running_version: Option<&str>,
) -> Result<Asset, String> {
    let cur_v = running_version.and_then(|v| current_version(app, v));
    if let (Some(rel_v), Some(cur_v)) = (release.version.as_ref(), cur_v.as_ref())
        && !version::offers_update(rel_v, cur_v)
    {
        // Compare the effective version: an explicit pretend version also exercises installation.
        // Without that opt-in, a build from source requires a strictly higher release.
        return Err(format!("{} {} is not newer than currently running version {}", app.name, release.version_label(), cur_v));
    }
    let (asset, _) = pick_asset(release, &[app.id], platform, &[install.kind()])
        .ok_or_else(|| format!("{} {} has no {} for {}", app.name, release.version_label(), install.kind().label(), platform.label()))?;
    crate::install::bind_artifact_version(app, release, asset)?;
    crate::install::check_download_link(app, release, asset)?;
    // Nothing is downloaded for a copy that can't install it.
    #[cfg(windows)]
    windows_precheck(app, install, paths)?;
    #[cfg(not(windows))]
    let _ = paths;
    Ok(asset.clone())
}

/// Whether this system can replace a copy installed this way.
fn can_replace(install: &Install) -> bool {
    match install {
        #[cfg(target_os = "macos")]
        Install::MacApp(_) => true,
        #[cfg(target_os = "linux")]
        Install::AppImage(_) | Install::Package(..) => true,
        #[cfg(target_os = "linux")]
        Install::Flatpak => flatpak_level().is_some(),
        #[cfg(windows)]
        Install::Msi(_) => true,
        #[cfg(windows)]
        Install::Portable(exe) | Install::Standalone(exe) => exe.parent().is_some(),
        #[cfg(unix)]
        Install::Standalone(_) => true,
        #[allow(unreachable_patterns)]
        _ => false,
    }
}

fn cannot_update_itself(app: &App) -> String {
    format!("this copy of {} can't update itself; download the new version instead", app.name)
}

/// Like [`prepare_update`], with an explicit choice of Windows Installer progress UI.
#[allow(clippy::too_many_arguments)]
pub fn prepare_update_with_options(
    app: &App,
    install: &Install,
    release: &Release,
    platform: Platform,
    http: &Http,
    paths: &Paths,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
    last: &dyn Fn() -> Result<(), String>,
    running_version: Option<&str>,
    options: UpdateOptions,
) -> Result<Restart, String> {
    // The option only changes Windows MSI helpers.
    #[cfg(not(windows))]
    let _ = options;
    let asset = checked_asset(app, install, release, platform, paths, running_version)?;
    let mut job = Job { http, paths, stop, phase, install_locations: &Default::default(), replace: false };
    #[cfg(not(windows))]
    let recorded = keep_download(paths, &asset);
    let checked = install::download(release, &asset, &mut job)?;
    let file = checked.file.clone();
    #[cfg(windows)]
    windows_check_download(app, install, &file)?;
    // The restart ends this process: nothing else may be under way.
    last()?;
    phase(JobPhase::Installing);
    // Written before the swap starts. On Windows the helper does the swap, so the record is
    // written when it starts (see `windows_helper`): it clears the record when it fails, which a
    // write after it started could undo.
    #[cfg(not(windows))]
    mark_installed(paths, release);
    let pid = std::process::id();
    let scheduled = (|| -> Result<Restart, String> {
        match install {
            #[cfg(target_os = "macos")]
            Install::MacApp(bundle) => {
                let existing = Installed {
                    version: None,
                    source: InstallSource::MacApp,
                    location: bundle.display().to_string(),
                    package: None,
                    externally_managed: false,
                    origin: None,
                    installation: None,
                };
                let wait = install::macos::CheckTurn { stop, phase: &mut *phase };
                let placed = install::macos::install_dmg(
                    app,
                    &checked,
                    Some(&existing),
                    None,
                    false,
                    paths,
                    &install::macos::Expect::self_update(release),
                    wait,
                );
                after_install(paths, &file, recorded, &placed);
                let placed = placed?;
                Ok(relaunch_after_exit(app, pid, &[Path::new("/usr/bin/open").as_os_str(), placed.as_os_str()]))
            }
            #[cfg(target_os = "linux")]
            Install::AppImage(path) => {
                let result = replace_appimage(&checked, path);
                after_install(paths, &file, recorded, &result);
                result?;
                Ok(relaunch_after_exit(app, pid, &[path.as_os_str()]))
            }
            #[cfg(target_os = "linux")]
            Install::Package(kind, exe) => {
                // An app the launcher pinned doesn't update itself, so nothing is held here.
                let result = install::linux::install_package(*kind, &checked, None, crate::repo::Hold::Free, stop, phase);
                after_install(paths, &file, recorded, &result);
                result?;
                Ok(relaunch_after_exit(app, pid, &[exe.as_os_str()]))
            }
            #[cfg(target_os = "linux")]
            Install::Flatpak => {
                let system = match flatpak_level() {
                    Some(FlatpakLevel::System) => true,
                    Some(FlatpakLevel::User) => false,
                    // Re-read rather than trusting a stale guess: `--user` on a system copy
                    // would install a second one beside it.
                    None => return Err(cannot_update_itself(app)),
                };
                let id = app.bundle_id();
                // A stable release moves the bundle install onto the ArtCraft remote when it has
                // this version (crate::repo); anything else installs the downloaded bundle.
                let version = install::flatpak_remote_version(app, PackageKind::Flatpak, false, release.prerelease, false, release.version.as_ref());
                let result = match (system, version) {
                    (true, Some(version)) => install::linux::update_system_flatpak("--system", &id, Some(version), &checked, stop, phase).map(drop),
                    (false, Some(version)) => install::linux::update_user_flatpak(app, &id, version, &checked, stop, phase),
                    (system, None) => install::linux::update_flatpak_bundle(&checked, &id, system, stop, phase),
                };
                after_install(paths, &file, recorded, &result);
                result?;
                relaunch_flatpak_after_exit(app)
            }
            #[cfg(windows)]
            Install::Msi(exe) => windows_helper(app, paths, release, pid, exe, &msi_finish(&checked, options.quiet_msi)?),
            #[cfg(windows)]
            Install::Portable(exe) | Install::Standalone(exe) => {
                exe.parent().ok_or_else(|| format!("{} isn't in a folder", app.name))?;
                windows_helper(app, paths, release, pid, exe, &portable_finish(&checked, paths))
            }
            #[cfg(unix)]
            Install::Standalone(exe) => {
                let result = replace_standalone(app, paths, &checked, exe);
                after_install(paths, &file, recorded, &result);
                result?;
                Ok(relaunch_after_exit(app, pid, &[exe.as_os_str()]))
            }
            #[allow(unreachable_patterns)]
            _ => {
                let _ = (pid, &file);
                Err(cannot_update_itself(app))
            }
        }
    })();
    let scheduled = unmark_unless_scheduled(paths, scheduled);
    // On macOS and Linux the update is in place once it is prepared.
    #[cfg(not(windows))]
    if scheduled.is_ok() {
        record_done(paths, &release.version_label());
    }
    scheduled
}

#[cfg(test)]
pub(crate) mod tests;
