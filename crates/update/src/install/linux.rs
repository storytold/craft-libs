//! Linux installs: distro packages, Flatpak launcher tarball and AppImage.

use std::ffi::{OsStr, OsString};
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use crate::distro;
use crate::protocol::CANCELLED;
use crate::repo::Hold;
use crate::version::{self, Version};

use super::{
    App, CHANGED, Checked, INSTALLER, InstallSource, Installed, JobPhase, NOT_COPIED, PackageKind, Path, PathBuf, Paths, Record, SHARED_CALL,
    SYSTEM_BIN_DIRS, Stop, cancelled, find_in, kill_on_cancel, pkexec, process, root_outcome, root_step, run_as_root, swap_into_place, tree, turn,
    with_absolute_program,
};

/// apt waits this long for another package tool (a software centre, automatic updates) to
/// let go of its lock, instead of failing at once.
const APT_WAITS: &str = "DPkg::Lock::Timeout=60";

/// A package tool that root commands can run, from the same directories `run_as_root` uses.
fn system_tool(name: &str) -> Option<PathBuf> {
    find_in(&SYSTEM_BIN_DIRS, OsStr::new(name))
}

/// Where commands that need root go: the installer's queue, then `pkexec`.
pub struct Root<'a> {
    /// The queue root commands wait their turn in.
    pub queue: &'a crate::queue::Queue,
    /// Runs a command line as root.
    pub run: &'a (dyn Fn(&[&OsStr]) -> Result<(), String> + Sync),
    /// A `flatpak` command, set up as the installer runs it.
    pub flatpak: &'a (dyn Fn() -> std::process::Command + Sync),
}

const SYSTEM: Root<'static> = Root { queue: &INSTALLER, run: &run_as_root, flatpak: &process::flatpak_command_c };

/// Runs `command package` as root to remove a package. Jobs waiting for the same command go into
/// one call (`apt-get remove a b`), so the password is asked for once.
fn remove_as_root(root: &Root<'_>, command: Vec<OsString>, package: &str, stop: &Stop, phase: &mut dyn FnMut(JobPhase)) -> Result<(), String> {
    root.queue.batched(command, package.into(), &cancelled(stop), &mut turn(phase, JobPhase::Removing), &|command, targets| {
        let args: Vec<&OsStr> = command.iter().chain(targets).map(OsString::as_os_str).collect();
        // root/unchecked: allow(a removal names a package and takes no file)
        shared_outcome((root.run)(&args), targets.len())
    })
}

/// Runs `command copy` as root, where `copy` is a checked copy of `download` that only root can
/// change (see [`root_step`]). Jobs waiting for the same command go into one call
/// (`apt-get install a.deb b.deb`), so the password is asked for once. A command that adds the
/// package repository does so only if `allowed` still says so when its turn comes, and holds the
/// packages `pinned` names then ([`crate::repo::recheck_move`]).
pub(super) fn install_as_root(
    root: &Root<'_>,
    command: &[impl AsRef<OsStr>],
    download: &Checked,
    allowed: &dyn Fn(&str) -> bool,
    pinned: &dyn Fn(&str) -> Result<Vec<String>, String>,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
) -> Result<(), String> {
    let command = command.iter().map(|arg| arg.as_ref().to_os_string()).collect();
    root.queue.batched(command, root_step::target(download), &cancelled(stop), &mut turn(phase, JobPhase::Installing), &|command, targets| {
        let mut command = command.to_vec();
        crate::repo::recheck_move(&mut command, allowed, pinned);
        let command: Vec<&OsStr> = command.iter().map(OsString::as_os_str).collect();
        let args = root_step::with_checked_copies(&with_absolute_program(&SYSTEM_BIN_DIRS, &command)?, targets);
        let args: Vec<&OsStr> = args.iter().map(OsString::as_os_str).collect();
        // root/unchecked: allow(the command takes the checked copies)
        shared_outcome((root.run)(&args), targets.len())
    })
}

/// What one call's result means for each of the `count` apps it handled: a failure can't be
/// pinned on one of them, and trying each again by itself would ask for the password each time.
pub fn shared_outcome(result: Result<(), String>, count: usize) -> Result<(), String> {
    match result {
        Err(e) if count > 1 && e != CANCELLED => Err(format!("{e} while handling {count} {SHARED_CALL}")),
        other => other,
    }
}

/// The command that installs (or upgrades) a downloaded system package.
pub fn install_command(kind: PackageKind) -> Option<&'static [&'static str]> {
    match kind {
        // apt resolves dependencies and records the package like any other.
        PackageKind::Deb => Some(&["apt-get", "-o", APT_WAITS, "install", "-y", "--allow-downgrades"]),
        PackageKind::Rpm if system_tool("dnf").is_some() => Some(&["dnf", "install", "-y"]),
        PackageKind::Rpm if system_tool("zypper").is_some() => {
            Some(&["zypper", "--non-interactive", "install", "--allow-unsigned-rpm", "--oldpackage"])
        }
        PackageKind::Rpm => Some(&["rpm", "-U", "--replacepkgs", "--oldpackage"]),
        PackageKind::ArchPkg => Some(&["pacman", "-U", "--noconfirm"]),
        _ => None,
    }
}

/// Fedora Atomic (Silverblue, Kinoite, Bazzite…): rpm-ostree manages the root filesystem and
/// `dnf install` of a local package is refused (Bazzite wraps `/usr/bin/dnf` to say so).
fn immutable_ostree() -> bool {
    Path::new("/run/ostree-booted").exists()
}

/// What this system can install, ordered with the best default first.
///
/// The default package format aligns with how the user installed the launcher itself:
/// - Running as a Flatpak: prefers Flatpak (per-user, desktop integration). When the host
///   has no usable Flatpak (none installed, or `flatpak-spawn` refused) it prefers the
///   release tarball instead, which the launcher unpacks and runs inside the sandbox; an
///   AppImage cannot mount there and a distro package needs root, so both are dead ends.
/// - Running as an AppImage: prefers AppImage.
/// - Otherwise (system install): prefers the distro's own package format (`.deb` on the
///   Debian family, `.rpm` on the Fedora, Red Hat and SUSE families, `.pkg.tar.zst` on Arch,
///   read from `os-release` rather than from whichever tools are on `PATH`), then Flatpak if
///   available, then AppImage.
pub fn available_kinds() -> Vec<PackageKind> {
    let flatpak = process::is_flatpak_available();
    let is_flatpak = process::in_sandbox();
    let is_appimage = std::env::var_os("APPIMAGE").is_some();
    let root = pkexec().is_some();
    let os = ["/etc/os-release", "/usr/lib/os-release"].iter().find_map(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    let native = distro::native_package(&distro::parse_os_release(&os));
    // An ostree system can't take .deb or .rpm installs, whatever os-release says.
    let root = root && !immutable_ostree();
    let can_deb = root && native == Some(PackageKind::Deb) && system_tool("apt-get").is_some() && system_tool("dpkg").is_some();
    let can_rpm = root && native == Some(PackageKind::Rpm) && system_tool("rpm").is_some();
    let can_arch = root && native == Some(PackageKind::ArchPkg) && system_tool("pacman").is_some() && crate::detect::linux::has_pacman_db();
    order_available_kinds(is_flatpak, is_appimage, flatpak, can_deb, can_rpm, can_arch)
}

pub(crate) fn order_available_kinds(
    is_flatpak: bool,
    is_appimage: bool,
    flatpak_available: bool,
    can_deb: bool,
    can_rpm: bool,
    can_arch: bool,
) -> Vec<PackageKind> {
    let mut kinds = Vec::new();
    if is_flatpak && flatpak_available {
        kinds.push(PackageKind::Flatpak);
    } else if is_flatpak {
        kinds.push(PackageKind::TarGz);
    } else if is_appimage {
        kinds.push(PackageKind::AppImage);
    }

    if can_deb {
        kinds.push(PackageKind::Deb);
    }
    if can_rpm {
        kinds.push(PackageKind::Rpm);
    }
    if can_arch {
        kinds.push(PackageKind::ArchPkg);
    }

    if flatpak_available && !kinds.contains(&PackageKind::Flatpak) {
        kinds.push(PackageKind::Flatpak);
    }
    // The tarball runs inside the sandbox, so it is only ever offered there.
    if is_flatpak && !kinds.contains(&PackageKind::TarGz) {
        kinds.push(PackageKind::TarGz);
    }
    if !kinds.contains(&PackageKind::AppImage) {
        kinds.push(PackageKind::AppImage);
    }
    kinds
}

/// Flags for `flatpak install` of one bundle. A per-user install stays noninteractive.
/// A system-wide install is also noninteractive: it runs under `pkexec`, which asks for the
/// password. Flatpak's own install-bundle action does not. Its polkit message needs `$(path)`,
/// and current polkit denies the action when that detail is missing, with no dialog.
pub(crate) fn flatpak_bundle_flags(system: bool) -> &'static [&'static str] {
    if system {
        &["install", "--system", "-y", "--noninteractive", "--reinstall", "--bundle"]
    } else {
        &["install", "--user", "-y", "--noninteractive", "--reinstall", "--bundle"]
    }
}

/// Reinstalls a checked bundle through `pkexec` on the host.
pub(super) fn system_bundle_args(pkexec: Option<&Path>, bundle: &Checked) -> Vec<OsString> {
    let mut args = root_prefix(pkexec);
    let command: Vec<&str> = std::iter::once("/usr/bin/flatpak").chain(flatpak_bundle_flags(true).iter().copied()).collect();
    args.extend(root_step::with_checked_copies(&command, &[root_step::target(bundle)]));
    args
}

/// The `pkexec` that [`system_bundle_args`] and [`system_flatpak_args`] take: `None` in a sandbox,
/// where the host's is used.
type FindPkexec<'a> = dyn Fn() -> Result<Option<PathBuf>, String> + 'a;

fn host_pkexec() -> Result<Option<PathBuf>, String> {
    if process::in_sandbox() {
        return Ok(None);
    }
    // root/unchecked: allow(both callers build the command with a checked copy of the bundle)
    pkexec().map(Some).ok_or_else(|| "installing system-wide needs polkit (pkexec), which isn't installed".into())
}

fn system_bundle_command(find_pkexec: &FindPkexec<'_>, bundle: &Checked) -> Result<std::process::Command, String> {
    let args = system_bundle_args(find_pkexec()?.as_deref(), bundle);
    let mut cmd = process::command(&args[0]);
    cmd.args(&args[1..]);
    Ok(cmd)
}

pub(crate) fn flatpak_bundle_error(output: &std::process::Output) -> Result<(), String> {
    if output.status.success() {
        return Ok(());
    }
    // pkexec's own outcomes (the password prompt was dismissed, or no permission was given) and
    // those of the root step's copy.
    if matches!(output.status.code(), Some(126 | 127 | CHANGED | NOT_COPIED)) {
        let detail = String::from_utf8_lossy(&output.stderr);
        log::warn!("flatpak bundle install ended with {:?}: {}", output.status.code(), detail.trim());
        return root_outcome(output.status.code());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let err = stderr.trim();
    let err = if err.is_empty() { String::from_utf8_lossy(&output.stdout).trim().to_string() } else { err.to_string() };
    if err.is_empty() {
        Err("Flatpak couldn't install the bundle (it needs the Flathub remote for its runtime)".into())
    } else {
        let clean_err = err.strip_prefix("error: ").or_else(|| err.strip_prefix("Error: ")).unwrap_or(&err);
        Err(format!("Flatpak couldn't install the bundle: {clean_err}"))
    }
}

/// Puts a self-update's `.flatpak` bundle in place. `system` replaces the system-wide copy
/// through `pkexec`. Per-user stays a normal `flatpak install --user`, which needs no password.
pub(crate) fn update_flatpak_bundle(download: &Checked, id: &str, system: bool, stop: &Stop, phase: &mut dyn FnMut(JobPhase)) -> Result<(), String> {
    let system: Option<&FindPkexec<'_>> = if system { Some(&host_pkexec) } else { None };
    update_flatpak_bundle_via(&SYSTEM, download, id, system, stop, phase)
}

/// An app never uninstalls itself here: its download goes after this, so a failed install would
/// leave nothing. "Already installed" means an earlier update landed and never restarted.
/// `system` is `None` for a per-user install and otherwise finds the `pkexec` for a system-wide install.
pub(crate) fn update_flatpak_bundle_via(
    root: &Root<'_>,
    download: &Checked,
    id: &str,
    system: Option<&FindPkexec<'_>>,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
) -> Result<(), String> {
    match install_flatpak_bundle_via(root, download, None, system, stop, phase) {
        Err(e) if already_installed(&e, id) => {
            log::info!("{id} is already installed: only the restart is left");
            Ok(())
        }
        result => result,
    }
}

/// The bundle a per-user `flatpak install` gets on its standard input, as a path. `flatpak-spawn
/// --host` passes standard input on, so the path also works for the host's Flatpak.
pub(crate) const BUNDLE_ON_STDIN: &str = "/proc/self/fd/0";

/// Where `flatpak install` gets its bundle from.
enum BundleSource<'a> {
    /// A per-user install reads this copy of the download, which has no name and matched the SHA-256.
    Copy(std::fs::File),
    /// The root step of a system-wide install copies the download and checks the copy. This finds its `pkexec`.
    RootStep(&'a FindPkexec<'a>),
}

/// Installs a downloaded `.flatpak` bundle. `bundle` is the app id it holds, for a per-user install
/// that may uninstall that app first. `system` finds the `pkexec` for a system-wide install.
/// A per-user install reads a copy of the download that has no name and matched the SHA-256, and a
/// system-wide one is checked again by the root step.
fn install_flatpak_bundle_via(
    root: &Root<'_>,
    download: &Checked,
    bundle: Option<&str>,
    system: Option<&FindPkexec<'_>>,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
) -> Result<(), String> {
    let file = &download.file;
    let install_one = |source: &BundleSource<'_>| {
        log::info!("executing flatpak install --reinstall --bundle for {}", file.display());
        let mut cmd = match source {
            BundleSource::RootStep(find_pkexec) => system_bundle_command(find_pkexec, download)?,
            BundleSource::Copy(copy) => {
                let copy = copy.try_clone().map_err(|e| format!("couldn't pass {} to Flatpak ({e})", file.display()))?;
                // The C locale keeps the "already installed" error below readable.
                let mut cmd = (root.flatpak)();
                cmd.args(flatpak_bundle_flags(false)).arg(BUNDLE_ON_STDIN).stdin(copy);
                cmd
            }
        };
        let output = cmd.output().map_err(|e| format!("couldn't start Flatpak ({e})"))?;
        if output.status.success() {
            log::info!("flatpak install succeeded for {}", file.display());
        }
        flatpak_bundle_error(&output)
    };
    // Inside the queue: an uninstall racing another bundle install can drop its remote.
    let install = || {
        // Made once, before anything is uninstalled: both tries read the same bytes.
        let source = match system {
            Some(find_pkexec) => BundleSource::RootStep(find_pkexec),
            None => BundleSource::Copy(download.unnamed_copy(file.parent().ok_or("the download isn't in a folder")?)?),
        };
        let result = install_one(&source);
        match bundle {
            Some(id) if result.as_ref().is_err_and(|e| already_installed(e, id)) && reinstall_by_hand(root) => {
                log::info!("{id} is already installed and this Flatpak can't reinstall a bundle: uninstalling it first");
                // No `--delete-data`: the app's files stay for the next install.
                if !(root.flatpak)().args(["uninstall", "--user", "-y", "--noninteractive", id]).status().is_ok_and(|s| s.success()) {
                    log::warn!("couldn't uninstall {id} to install its bundle again");
                    return result;
                }
                install_one(&source)
                    .map_err(|e| format!("{e} (It was uninstalled first. Its data is kept, and Install tries again with the same download.)"))
            }
            _ => result,
        }
    };
    root.queue.alone(&cancelled(stop), &mut turn(phase, JobPhase::Installing), install).unwrap_or(Err(CANCELLED.into()))
}

/// Why a Flatpak bundle install didn't move onto the ArtCraft remote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MoveError {
    /// A step failed or the job was stopped, and the installed app is as it was.
    Unchanged(String),
    /// The app is gone, or another build of it is installed. The caller puts the downloaded bundle
    /// in, also when the job was stopped in the meantime.
    Changed(String),
}

impl std::fmt::Display for MoveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Unchanged(why) | Self::Changed(why)) = self;
        f.write_str(why)
    }
}

impl std::error::Error for MoveError {}

impl From<String> for MoveError {
    fn from(why: String) -> Self {
        Self::Unchanged(why)
    }
}

impl From<&str> for MoveError {
    fn from(why: &str) -> Self {
        Self::Unchanged(why.into())
    }
}

/// Moves a per-user Flatpak bundle install onto the ArtCraft remote ([`crate::repo`]), when
/// the remote has exactly `expected`. `Ok(false)`: not moved, and nothing changed, so the
/// downloaded bundle goes in as before; that is also the answer for a Flatpak older than 1.17.1 or
/// one whose version can't be read. A system-wide install needs root to add the remote and goes
/// through [`update_system_flatpak`] instead.
pub fn migrate_bundle_to_oci(
    app: &App,
    installed: &Installed,
    expected: &Version,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
) -> Result<bool, MoveError> {
    migrate_bundle_to_oci_via(installed, crate::repo::allowed("flatpak"), |id| {
        migrate_user_bundle_in_turn(&watched_flatpak, app, id, expected, stop, phase)
    })
}

pub(super) fn migrate_bundle_to_oci_via(
    installed: &Installed,
    allowed: bool,
    migrate: impl FnOnce(&str) -> Result<bool, MoveError>,
) -> Result<bool, MoveError> {
    if installed.source != InstallSource::Flatpak || installed.externally_managed || installed.installation.as_deref() != Some("user") {
        return Ok(false);
    }
    // Only bundle-created origins qualify; never redirect another repository's install.
    if !installed.origin.as_deref().is_some_and(|origin| origin.ends_with("-origin")) {
        return Ok(false);
    }
    let id = installed.package.as_deref().ok_or("Flatpak installation has no package ID")?;
    if !allowed {
        return Ok(false);
    }
    migrate(id)
}

/// [`migrate_bundle_to_oci`] for the per-user install of `id`, known to come from a bundle.
pub fn migrate_user_bundle(app: &App, id: &str, expected: &Version, stop: &Stop, phase: &mut dyn FnMut(JobPhase)) -> Result<bool, MoveError> {
    if !crate::repo::allowed("flatpak") {
        return Ok(false);
    }
    migrate_user_bundle_in_turn(&watched_flatpak, app, id, expected, stop, phase)
}

/// [`migrate_user_bundle_via`] once no other installer is running, if the catalog still allows it then.
pub(super) fn migrate_user_bundle_in_turn(
    flatpak_command: &dyn Fn() -> std::process::Command,
    app: &App,
    id: &str,
    expected: &Version,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
) -> Result<bool, MoveError> {
    phase(JobPhase::Installing);
    let migrate = |allowed| if allowed { migrate_user_bundle_via(flatpak_command, app, id, expected, stop) } else { Ok(false) };
    flatpak_move_in_turn(SYSTEM.queue, &crate::repo::allowed, stop, phase, migrate).unwrap_or_else(|| Err(CANCELLED.into()))
}

/// Runs `work` once no other installer in `queue` is running, and tells it whether `allowed` lets
/// a Flatpak move at that time: the wait can outlast the catalog that allowed it, or a newer one
/// can stop the moves. `None` when the job was cancelled during the wait.
pub(super) fn flatpak_move_in_turn<R>(
    queue: &crate::queue::Queue,
    allowed: &dyn Fn(&str) -> bool,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
    work: impl FnOnce(bool) -> R,
) -> Option<R> {
    queue.alone(&cancelled(stop), &mut turn(phase, JobPhase::Installing), || work(allowed("flatpak")))
}

/// [`migrate_user_bundle`] with the commands `flatpak_command` makes, whatever the catalog allows.
pub(crate) fn migrate_user_bundle_via(
    flatpak_command: &dyn Fn() -> std::process::Command,
    app: &App,
    id: &str,
    expected: &Version,
    stop: &Stop,
) -> Result<bool, MoveError> {
    if !app.repo.starts_with("storytold/") {
        return Ok(false);
    }
    stop.check()?;
    let mut version = flatpak_command();
    version.arg("--version");
    let (cancel, started) = (kill_on_cancel(stop), std::time::Instant::now());
    let in_time = || if started.elapsed() < Duration::from_secs(10) { Ok(()) } else { Err("flatpak --version took too long".to_string()) };
    let version = match process::cancellable_output(version, || cancel().and_then(|()| in_time())) {
        Ok(output) if output.status.success() => Ok(String::from_utf8_lossy(&output.stdout).into_owned()),
        Ok(output) => Err(format!("flatpak --version ended with {}", output.status)),
        Err(e) if e == CANCELLED => return Err(e.into()),
        Err(e) => Err(e),
    };
    if !version.as_deref().is_ok_and(checks_oci_signatures) {
        log::info!("{id} stays a bundle: the move needs Flatpak 1.17.1 or newer, and the version check gave {version:?}");
        return Ok(false);
    }
    // `cancellable` is false for steps that must not stop part-way: killing flatpak-spawn
    // doesn't wait for the host transaction, and `--reinstall` removes the old ref first.
    let flatpak = |args: &[&str], cancellable: bool| -> Result<String, String> {
        let mut cmd = flatpak_command();
        cmd.arg("--user").args(args);
        if cancellable {
            stop.check()?; // paused or cancelled: start no further command
        }
        let end = kill_on_cancel(stop);
        let output = process::cancellable_output(cmd, || if cancellable { end() } else { Ok(()) })?;
        if !output.status.success() {
            return Err(format!("Flatpak OCI migration failed: {}", String::from_utf8_lossy(&output.stderr).trim()));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    };
    let run = |args: &[&str]| flatpak(args, true);
    // Only an install from a bundle moves: one already on a repository stays where it is, and
    // an app that isn't installed has nothing to move.
    let Ok(origin) = run(&["info", "--show-origin", id]) else { return Ok(false) };
    if !origin.trim().ends_with("-origin") {
        return Ok(false);
    }
    let reference = run(&["info", "--show-ref", id])?;
    let reference = reference.trim();
    if !is_release_ref(reference, id) {
        return Ok(false);
    }
    let remotes = run(&["remotes", "--show-disabled", "--columns=name,url"])?;
    let found = remotes.lines().find_map(|line| {
        let (name, _) = line.split_once('\t')?;
        // An app on a remote named like a bundle's own still counts as a bundle install.
        (!name.ends_with("-origin") && crate::packages::is_artcraft_remote(name, line)).then(|| name.to_string())
    });
    let (remote, add) = match found {
        Some(remote) => (remote, None),
        None => {
            if remotes.lines().any(|line| line.split('\t').next() == Some(crate::repo::FLATPAK_REMOTE)) {
                return Err("The artcraft-oci remote points to a different repository".into());
            }
            // From the built-in descriptor, so the key it trusts isn't fetched.
            let mut builder = tempfile::Builder::new();
            builder.suffix(".flatpakrepo");
            // The host cannot see a sandbox's private /tmp. Its per-app cache has the same absolute path on both sides.
            let descriptor = if process::in_sandbox() {
                let cache = std::env::var_os("XDG_CACHE_HOME").map(std::path::PathBuf::from).filter(|dir| dir.is_absolute());
                builder.tempfile_in(cache.ok_or("No host-visible Flatpak cache directory")?)
            } else {
                builder.tempfile()
            }
            .map_err(|e| e.to_string())?;
            std::fs::write(descriptor.path(), crate::repo::FLATPAKREPO).map_err(|e| e.to_string())?;
            let descriptor = descriptor.path().to_string_lossy().into_owned();
            // Without `--if-not-exists` this fails for a remote another program added meanwhile, so
            // `added` is only true for the one that may be taken back below. Neither command stops
            // part-way: a cancel in between would leave the remote behind.
            let add = flatpak(&["remote-add", "--from", crate::repo::FLATPAK_REMOTE, &descriptor], false);
            (crate::repo::FLATPAK_REMOTE.to_string(), Some(add))
        }
    };
    let added = add.as_ref().is_some_and(Result::is_ok);
    let switch = || -> Result<bool, MoveError> {
        if let Some(add) = add {
            let remotes = flatpak(&["remotes", "--show-disabled", "--columns=name,url"], false)?;
            if !crate::packages::is_artcraft_remote(&remote, &remotes) {
                add?;
                return Err("The artcraft-oci remote points to a different repository".into());
            }
        }
        // The Version column comes from the remote's AppStream catalog, which Flatpak only
        // fetches on demand; without a refresh a new remote lists refs with empty versions.
        run(&["update", "--appstream", &remote])?;
        let refs = run(&["remote-ls", "--app", "--columns=ref,version,commit:full", &remote])?;
        if !crate::packages::oci_ref_available(reference, expected, &refs)? {
            return Ok(false);
        }
        let commit = refs
            .lines()
            .find_map(|line| {
                let mut fields = line.split('\t');
                (fields.next()? == reference).then(|| fields.nth(1)).flatten()
            })
            .filter(|hash| hash.len() >= 12 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or("No commit for the selected Flatpak release")?;
        let old_commit = run(&["info", "--show-commit", id])?;
        stop.check()?;
        if let Err(e) = flatpak(&["install", "--reinstall", "-y", "--noninteractive", &remote, reference], false) {
            let kept = flatpak(&["info", "--show-origin", id], false).is_ok_and(|current| current.trim() == origin.trim())
                && flatpak(&["info", "--show-commit", id], false).is_ok_and(|current| current.trim() == old_commit.trim());
            return Err(if kept { MoveError::Unchanged(e) } else { MoveError::Changed(e) });
        }
        // For an OCI remote `remote-ls` lists the image's digest. `info` prints it as the Alt-id, and
        // the commit Flatpak made from the image is another one. The labels are translated.
        let info = flatpak(&["info", id], false).map_err(MoveError::Changed)?;
        if !info.split_whitespace().any(|word| word.starts_with(commit)) {
            return Err(MoveError::Changed("The Flatpak release changed during installation".into()));
        }
        let origin = flatpak(&["info", "--show-origin", id], false).map_err(MoveError::Changed)?;
        if origin.trim() != remote {
            return Err(MoveError::Changed("Flatpak did not switch the installed app to the ArtCraft OCI remote".into()));
        }
        Ok(true)
    };
    let moved = switch();
    if added && !matches!(moved, Ok(true)) {
        // Nothing moved: take back the remote this added, so the installation is as it was.
        // Flatpak refuses while anything is installed from it (another app's migration).
        if let Err(e) = flatpak(&["remote-delete", &remote], false) {
            log::info!("kept the {remote} remote: {e}");
        }
    }
    moved
}

/// Whether `reference` is what a release bundle of the app `id` installs for this program's
/// architecture: `app/<id>/<arch>/stable`. Rust and Flatpak have the same names for the
/// architectures that a release has.
pub(super) fn is_release_ref(reference: &str, id: &str) -> bool {
    reference == format!("app/{id}/{}/stable", std::env::consts::ARCH)
}

/// What a job does after an attempt to move a per-user bundle install.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AfterMove {
    /// Nothing: the app comes from the remote now.
    Moved,
    /// Install the downloaded bundle.
    Install,
    /// Install the downloaded bundle even when the job is stopped: the app is gone or another build.
    Repair,
}

/// Reads the result of [`migrate_user_bundle`] for `name`. A stop ends the job here unless the app
/// is gone or changed and needs repair.
pub(crate) fn after_move(name: &str, moved: Result<bool, MoveError>, stop: &Stop) -> Result<AfterMove, String> {
    match moved {
        Ok(true) => return Ok(AfterMove::Moved),
        Ok(false) => {}
        Err(e) => {
            log::warn!("{name}: staying on its bundle this time: {e}");
            if matches!(e, MoveError::Changed(_)) {
                return Ok(AfterMove::Repair);
            }
        }
    }
    stop.check()?;
    Ok(AfterMove::Install)
}

/// Puts a self-update's release in place on the per-user install of `id`: from the ArtCraft remote
/// when that has `version`, otherwise from the downloaded bundle.
pub(crate) fn update_user_flatpak(
    app: &App,
    id: &str,
    version: &Version,
    bundle: &Checked,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
) -> Result<(), String> {
    let never = Stop::default();
    let stop = match after_move(id, migrate_user_bundle(app, id, version, stop, phase), stop)? {
        AfterMove::Moved => return Ok(()),
        AfterMove::Install => stop,
        AfterMove::Repair => &never,
    };
    update_flatpak_bundle(bundle, id, false, stop, phase)
}

/// The option that names the Flatpak installation a copy is in, for [`update_system_flatpak`].
/// `None` for a per-user copy, and for one that isn't a Flatpak bundle.
pub(crate) fn shared_installation(existing: &Installed) -> Option<String> {
    if existing.source != InstallSource::Flatpak || existing.externally_managed {
        return None;
    }
    existing.installation.as_deref().filter(|scope| *scope != "user").map(flatpak_scope)
}

fn flatpak_scope(installation: &str) -> String {
    match installation {
        "user" => "--user".into(),
        "system" => "--system".into(),
        name => format!("--installation={name}"),
    }
}

pub(super) fn flatpak_uninstall_scopes(installation: Option<&str>) -> Vec<String> {
    match installation {
        Some(scope) => vec![flatpak_scope(scope)],
        None => vec![flatpak_scope("user"), flatpak_scope("system")],
    }
}

/// Puts a downloaded bundle's release in place on the system-wide (`--system`) or a named
/// (`--installation=…`) installation of `id`, and moves the app onto the ArtCraft remote when
/// that has `version` ([`crate::repo::SYSTEM_FLATPAK_SCRIPT`]). Flatpak's system helper won't add
/// the remote, so the whole step runs as root through `pkexec`: one password prompt, whichever
/// way it goes. The bundle goes in if no version is given, moves are off, the app isn't on a
/// stable ref or isn't from a bundle, Flatpak is older than 1.17.1, or the remote lacks the
/// version. `Ok(true)` means the app now updates from the remote. `Ok(false)` means the bundle
/// went in.
pub fn update_system_flatpak(
    installation: &str,
    id: &str,
    version: Option<&Version>,
    bundle: &Checked,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
) -> Result<bool, String> {
    let version = version.filter(|_| crate::repo::allowed("flatpak"));
    let reference = version
        .map(|_| {
            process::capture_flatpak(&["info", installation, "--show-ref", id], Duration::from_secs(10)).unwrap_or_else(|| {
                log::warn!("{id}: couldn't read its Flatpak ref in {installation}");
                String::new()
            })
        })
        // Without a ref the script installs the bundle.
        .filter(|reference| is_release_ref(reference.trim(), id))
        .unwrap_or_default();
    let pkexec = host_pkexec()?;
    let flatpak = if process::in_sandbox() {
        "/usr/bin/flatpak".into()
    } else {
        system_tool("flatpak").ok_or("this system has no flatpak to install a bundle with")?
    };
    system_flatpak_in_turn((pkexec.as_deref(), &flatpak), [installation, reference.trim(), id], version, bundle, stop, phase)
}

/// The root step of [`update_system_flatpak`] once no other installer is running: it tries the
/// remote only if the catalog still allows it then. `programs` are the `pkexec` that
/// [`system_flatpak_args`] takes and `flatpak`. `app` is the installation flag, the app's ref and
/// the app id.
pub(super) fn system_flatpak_in_turn(
    (pkexec, flatpak): (Option<&Path>, &Path),
    [installation, reference, id]: [&str; 3],
    version: Option<&Version>,
    bundle: &Checked,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
) -> Result<bool, String> {
    let run = |allowed: bool| {
        // An empty version makes the script install the bundle without trying the remote.
        let version = version.filter(|_| allowed).map(Version::to_string).unwrap_or_default();
        let args = system_flatpak_args(pkexec, flatpak, [installation, reference, &version, id], bundle);
        log::info!("{id}: moving the {installation} install onto the ArtCraft remote, or else installing {}", bundle.file.display());
        let output = process::command(&args[0]).args(&args[1..]).output().map_err(|e| format!("couldn't start Flatpak ({e})"))?;
        flatpak_bundle_error(&output)?;
        let migrated = system_flatpak_result(&String::from_utf8_lossy(&output.stdout))?;
        log::info!("{id}: {}", if migrated { "now updates from the ArtCraft remote" } else { "bundle installed" });
        Ok(migrated)
    };
    flatpak_move_in_turn(SYSTEM.queue, &crate::repo::allowed, stop, phase, run).unwrap_or(Err(CANCELLED.into()))
}

pub(super) fn system_flatpak_result(output: &str) -> Result<bool, String> {
    output
        .lines()
        .find_map(|line| match line {
            "ARTCRAFT-MIGRATED" => Some(true),
            "ARTCRAFT-BUNDLE" => Some(false),
            _ => None,
        })
        .ok_or_else(|| "Flatpak didn't report whether it installed the app".into())
}

/// The command line that runs [`crate::repo::SYSTEM_FLATPAK_SCRIPT`] as root on a checked copy of
/// `bundle`. `app` is the installation flag, the app's ref, the version and the app id.
pub(super) fn system_flatpak_args(pkexec: Option<&Path>, flatpak: &Path, app: [&str; 4], bundle: &Checked) -> Vec<OsString> {
    let script = crate::repo::SYSTEM_FLATPAK_SCRIPT;
    let command: Vec<&OsStr> =
        ["/bin/sh", "-c", script, "sh", script].map(OsStr::new).into_iter().chain([flatpak.as_os_str()]).chain(app.map(OsStr::new)).collect();
    let mut args = root_prefix(pkexec);
    args.extend(root_step::with_checked_copies(&command, &[root_step::target(bundle)]));
    args
}

/// What runs a command as root on the host: `pkexec`, reached through `flatpak-spawn` in a sandbox (`None`).
fn root_prefix(pkexec: Option<&Path>) -> Vec<OsString> {
    match pkexec {
        Some(path) => vec![path.as_os_str().to_os_string()],
        // root/unchecked: allow(both callers add a command that takes a checked copy of the bundle)
        None => ["flatpak-spawn", "--host", "pkexec"].map(OsString::from).into(),
    }
}

/// Whether `flatpak --version` names a Flatpak that checks an app from an OCI remote against the
/// remote's `SignatureLookaside`, which it does since 1.17.1
/// (<https://github.com/flatpak/flatpak/releases/tag/1.17.1>). Older versions ignore the key and
/// install the app without a signature check. A version that can't be read counts as an older one.
pub(crate) fn checks_oci_signatures(flatpak_version: &str) -> bool {
    let Some(version) = flatpak_version.trim_end_matches('\n').strip_prefix("Flatpak ") else { return false };
    let mut parts = version
        .splitn(3, '.')
        .map(|part| (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())).then(|| part.parse::<u64>().unwrap_or(u64::MAX)));
    matches!((parts.next(), parts.next(), parts.next()), (Some(Some(major)), Some(Some(minor)), Some(Some(patch))) if (major, minor, patch) >= (1, 17, 1))
}

/// A `flatpak` command, on the host when sandboxed. `--watch-bus` also terminates the host
/// command if the sandbox proxy exits.
fn watched_flatpak() -> std::process::Command {
    if process::in_sandbox() {
        let mut command = process::command("flatpak-spawn");
        command.args(["--host", "--watch-bus", "flatpak"]);
        command
    } else {
        process::command("flatpak")
    }
}

/// Updates an installed Flatpak from its remote repository (such as FlatPark).
pub fn update_flatpak_app(app: &App, id: &str, installation: Option<&str>, stop: &Stop, phase: &mut dyn FnMut(JobPhase)) -> Result<(), String> {
    phase(JobPhase::Installing);
    stop.check()?;
    let scope_arg = match installation {
        Some("user") => "--user".to_string(),
        Some("system") | None => "--system".to_string(),
        Some(named) => format!("--installation={named}"),
    };
    // Let Flatpak's system helper authorize system updates through polkit.
    let mut cmd = watched_flatpak();
    cmd.args(["update", &scope_arg, "-y", "--noninteractive", id]);
    let output = process::cancellable_output(cmd, kill_on_cancel(stop))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let err = stderr.trim();
    if err.is_empty() {
        Err(format!("Flatpak couldn't update {}", app.name))
    } else {
        let clean = err.strip_prefix("error: ").or_else(|| err.strip_prefix("Error: ")).unwrap_or(err);
        Err(format!("Flatpak couldn't update {}: {clean}", app.name))
    }
}

/// Whether a bundle install of `id` failed because the installation already has the bundle's
/// commit: Flatpak's "already installed", in the C locale. Any other failure leaves the app alone.
pub(crate) fn already_installed(err: &str, id: &str) -> bool {
    err.contains(&format!("{id} already installed"))
}

/// Whether the user's copy has to be uninstalled before its bundle installs again: Flatpak
/// before 1.16.2 ignores `--reinstall` for a bundle.
fn reinstall_by_hand(root: &Root<'_>) -> bool {
    let mut cmd = (root.flatpak)();
    cmd.arg("--version");
    process::run_command(cmd, "flatpak", Duration::from_secs(10)).is_ok_and(|v| ignores_bundle_reinstall(&v))
}

/// Whether `flatpak --version` names a Flatpak that ignores `--reinstall` for a bundle (flatpak
/// commit 4c5693b8 added it in 1.16.2).
pub(crate) fn ignores_bundle_reinstall(flatpak_version: &str) -> bool {
    flatpak_version.split_whitespace().last().and_then(version::parse).is_some_and(|v| v < Version::new(1, 16, 2))
}

/// Installs or upgrades a package with the system's tools. `download` holds the file, the SHA-256
/// it was checked against, and its size. The root step copies a .deb, .rpm, or Arch package and
/// compares the copy's SHA-256 with the checked value. A per-user Flatpak install reads a copy
/// without a name that was compared the same way. The copy is made in the download folder, so
/// that folder must be writable and have room for the copy. `bundle` is the app ID a Flatpak
/// bundle holds. `hold` says whether the system's own updates may replace a .deb, .rpm or Arch
/// package.
pub fn install_package(
    kind: PackageKind,
    download: &Checked,
    bundle: Option<&str>,
    hold: Hold,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
) -> Result<(), String> {
    if kind == PackageKind::Deb && system_tool("apt-get").is_none() {
        return Err("this system has no apt-get to install a Debian package with".into());
    }
    if kind == PackageKind::ArchPkg && system_tool("pacman").is_none() {
        return Err("this system has no pacman to install an Arch package with".into());
    }
    install_package_via(&SYSTEM, kind, download, bundle, hold, stop, phase)
}

/// [`install_package`] through `root` in place of the installer's queue and `pkexec`.
pub fn install_package_via(
    root: &Root<'_>,
    kind: PackageKind,
    download: &Checked,
    bundle: Option<&str>,
    hold: Hold,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
) -> Result<(), String> {
    install_package_with(&SYSTEM_BIN_DIRS, root, (kind, hold), download, bundle, stop, phase)
}

/// [`install_package_via`] with the package tool from the folders `programs`.
pub(super) fn install_package_with(
    programs: &[&str],
    root: &Root<'_>,
    (kind, hold): (PackageKind, Hold),
    download: &Checked,
    bundle: Option<&str>,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
) -> Result<(), String> {
    if let Some(command) = install_command(kind) {
        let command = repo_install_command(programs, kind, hold, command)?;
        let pinned = |format: &str| crate::pins::Pins::default_path().map_or_else(|| Ok(Vec::new()), |path| super::packages_to_hold(&path, format));
        return install_as_root(root, &command, download, &crate::repo::allowed, &pinned, stop, phase);
    }
    match kind {
        PackageKind::Flatpak => install_flatpak_bundle_via(root, download, bundle, None, stop, phase),
        other => Err(format!("{} isn't a system package", other.label())),
    }
}

/// The [`crate::repo`] format of a package a system package manager installed, if it has one.
fn package_kind(source: InstallSource) -> Option<PackageKind> {
    match source {
        InstallSource::Deb => Some(PackageKind::Deb),
        InstallSource::Rpm => Some(PackageKind::Rpm),
        InstallSource::Pacman => Some(PackageKind::ArchPkg),
        _ => None,
    }
}

/// `command` with its program as an absolute path, followed in the same root call by adding the
/// ArtCraft repository for `kind` ([`crate::repo::wrap`]), so the system's own updates keep the
/// app current from then on, with `hold` applied. A program not found in the folders `programs` is
/// an error.
fn repo_install_command(programs: &[&str], kind: PackageKind, hold: Hold, command: &[&str]) -> Result<Vec<OsString>, String> {
    let command: Vec<&OsStr> = command.iter().map(OsStr::new).collect();
    Ok(crate::repo::wrap(kind, hold, with_absolute_program(programs, &command)?))
}

/// `command` with its program as an absolute path, releasing the holds Craft made on the packages
/// it removes ([`crate::repo::wrap_removal`]).
pub(super) fn removal_command(source: InstallSource, command: &[&str]) -> Result<Vec<OsString>, String> {
    let command: Vec<&OsStr> = command.iter().map(OsStr::new).collect();
    let command = with_absolute_program(&SYSTEM_BIN_DIRS, &command)?;
    Ok(match package_kind(source) {
        Some(kind) => crate::repo::wrap_removal(kind, command),
        None => command,
    })
}

/// Removes the app's system package with the tools of the package manager that installed it.
pub fn remove_package(app: &App, installed: &Installed, stop: &Stop, phase: &mut dyn FnMut(JobPhase)) -> Result<(), String> {
    let mut remove = |command: &[&str], package: &str| remove_as_root(&SYSTEM, removal_command(installed.source, command)?, package, stop, phase);
    match installed.source {
        InstallSource::Deb if system_tool("apt-get").is_some() => remove(&["apt-get", "-o", APT_WAITS, "remove", "-y"], app.id),
        InstallSource::Deb => remove(&["dpkg", "-r"], app.id),
        InstallSource::Rpm => {
            if system_tool("dnf").is_some() {
                remove(&["dnf", "remove", "-y"], app.id)
            } else {
                remove(&["rpm", "-e"], app.id)
            }
        }
        // The package detected (photocraft, photocraft-bin or photocraft-git).
        InstallSource::Pacman => remove(&["pacman", "-R", "--noconfirm"], installed.package.as_deref().unwrap_or(app.id)),
        InstallSource::Flatpak => {
            let id = app.bundle_id();
            for scope in flatpak_uninstall_scopes(installed.installation.as_deref()) {
                if scope != "--user" && !process::in_sandbox() {
                    return remove(&["flatpak", "uninstall", &scope, "-y", "--noninteractive"], &id);
                }
                if process::flatpak_command().args(["uninstall", &scope, "-y", "--noninteractive", &id]).status().is_ok_and(|s| s.success()) {
                    return Ok(());
                }
            }
            Err(format!("couldn't uninstall {id}"))
        }
        other => Err(format!("{} isn't a system package", other.label())),
    }
}

/// Puts the AppImage `download` in place as `name`, in `destination` or the AppImage folder, made
/// executable. It writes over a file of that name only when `replace` or when `previous` records
/// it, and removes the earlier AppImage `previous` records elsewhere. A download that changed after
/// it was checked is an error. Returns the path it wrote and the files it removed.
pub fn install_appimage(
    download: &Checked,
    name: &str,
    destination: Option<&Path>,
    previous: Option<&Record>,
    replace: bool,
) -> Result<(PathBuf, Vec<PathBuf>), String> {
    let dir = match destination {
        Some(dir) => dir.to_path_buf(),
        None => {
            let dir = crate::detect::linux::appimage_dir().ok_or("no home folder")?;
            std::fs::create_dir_all(&dir).map_err(|e| format!("couldn't create {} ({e})", dir.display()))?;
            dir
        }
    };
    let dest = dir.join(name);
    let ours = previous.is_some_and(|r| r.kind == PackageKind::AppImage && r.path == dest);
    if std::fs::symlink_metadata(&dest).is_ok_and(|m| m.is_dir() || !(replace || ours && m.is_file())) {
        return Err(format!("{} already exists and wasn't installed by ArtCraft Launcher", dest.display()));
    }
    clear_staging(&dir, std::time::SystemTime::now());
    let staging = super::staging_dir(&dir)?;
    let partial = staging.path().join(name);
    let mut copy = std::fs::File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&partial)
        .map_err(|e| format!("couldn't create {} ({e})", partial.display()))?;
    download.copy_into(&mut copy)?;
    // The AppImage is the program the user just installed and must be executable; 0o755 is
    // not group/world-writable.
    copy.set_permissions(std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?; // NOSONAR
    // Linux doesn't start a program that is open for writing.
    drop(copy);
    std::fs::rename(&partial, &dest).map_err(|e| format!("couldn't put the AppImage in place ({e})"))?;
    let mut removed = Vec::new();
    if let Some(old) = previous.filter(|r| r.kind == PackageKind::AppImage && r.path != dest)
        && std::fs::remove_file(&old.path).is_ok()
    {
        removed.push(old.path.clone());
    }
    Ok((dest, removed))
}

/// How long a staging folder stays unchanged before it counts as left by an AppImage install
/// that ended partway.
const STAGING_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// Removes the staging folders in `dir` of AppImage installs that ended partway, with the
/// partial copies in them: folders named as [`super::STAGING`] describes that hold nothing or
/// only one regular file named `*.AppImage`, and have not changed for [`STAGING_AGE`] before
/// `now`. Other folders, backup folders included, are left alone. Failures are logged and the
/// install goes on.
pub(crate) fn clear_staging(dir: &Path, now: std::time::SystemTime) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let random = |rest: &str| rest.len() == 6 && rest.bytes().all(|b| b.is_ascii_alphanumeric());
    for folder in entries.flatten() {
        let path = folder.path();
        let ours = folder.file_name().to_str().and_then(|n| n.strip_prefix(super::STAGING)).is_some_and(random);
        if !ours || !folder.file_type().is_ok_and(|t| t.is_dir()) || !left_by_install(&path, now) {
            continue;
        }
        match std::fs::remove_dir_all(&path) {
            Ok(()) => log::info!("removed {}, left by an install that ended partway", path.display()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => log::warn!("couldn't remove {}, left by an install that ended partway ({e})", path.display()),
        }
    }
}

/// Whether `folder` holds nothing or only one regular file named `*.AppImage`, and neither the
/// folder nor that file has changed for [`STAGING_AGE`] before `now`.
fn left_by_install(folder: &Path, now: std::time::SystemTime) -> bool {
    let unchanged = |path: &Path| {
        std::fs::symlink_metadata(path).and_then(|m| m.modified()).is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age >= STAGING_AGE))
    };
    let Ok(entries) = std::fs::read_dir(folder) else { return false };
    let names: Vec<_> = entries.take(2).map(|e| e.map(|e| e.file_name())).collect();
    let partial = match names.as_slice() {
        [] => true,
        [Ok(only)] => {
            let copy = folder.join(only);
            Path::new(only).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("AppImage"))
                && std::fs::symlink_metadata(&copy).is_ok_and(|m| m.is_file())
                && unchanged(&copy)
        }
        _ => false,
    };
    partial && unchanged(folder)
}

/// Unpacks a release tarball (`bin/<app>`, `share/…`) into `<data>/apps/<app>`, a folder
/// only the launcher owns, and returns the app's binary. This is the fallback for the
/// Flatpak launcher when the host has no usable Flatpak: the app then runs inside the
/// sandbox instead of on the host. `bin` and `share` are swapped in one at a time, so an
/// update leaves the app's own `home/` beside them untouched. A tarball that changed after it
/// was checked is an error.
pub fn install_tree(app: &App, download: &Checked, paths: &Paths) -> Result<PathBuf, String> {
    let staged = paths.cache.join(format!("{}.new", app.id));
    let result = unpack_tree(app, download, &staged, paths);
    let _ = tree::remove_staging(&staged);
    result
}

fn unpack_tree(app: &App, download: &Checked, staged: &Path, paths: &Paths) -> Result<PathBuf, String> {
    let tree = tree::unpack(app, download, staged)?;
    // Verify tree root is strictly within staged and is not a symlink (CWE-59).
    let rel_tree = tree.strip_prefix(staged).map_err(|_| "staging layout escapes staging".to_string())?;
    let mut check_root = staged.to_path_buf();
    for part in rel_tree.components() {
        check_root.push(part);
        let meta = std::fs::symlink_metadata(&check_root).map_err(|e| format!("couldn't check {} ({e})", check_root.display()))?;
        if meta.file_type().is_symlink() {
            return Err("unpacked tree root is a symlink".into());
        }
    }
    // Validate the staged binary and set its mode *before* either swap: a rejected update
    // (e.g. a symlinked app binary) must never disturb the installed tree it replaces.
    let staged_bin = tree.join("bin").join(app.id);
    make_runnable_within(&tree, &staged_bin)?;
    let root = paths.apps().join(app.id);
    std::fs::create_dir_all(&root).map_err(|e| format!("couldn't create {} ({e})", root.display()))?;
    for dir in ["bin", "share"] {
        if tree.join(dir).is_dir() {
            swap_into_place(&tree.join(dir), &root.join(dir))?;
        }
    }
    Ok(root.join("bin").join(app.id))
}

/// Makes `bin` executable (0755) without ever following an archive-controlled symlink out of
/// the installation tree.
///
/// `bin` comes from an untrusted tarball. If it, or one of its ancestors inside `root`, is a
/// symlink, a plain `std::fs::set_permissions(bin, …)` would follow the link and change the
/// mode of an existing file *outside* the tree (CWE-59). We reject any symlinked component
/// before changing permissions, so the chmod can only ever reach a regular file that lives at
/// the verified path inside the launcher's own apps folder.
fn make_runnable_within(root: &Path, bin: &Path) -> Result<(), String> {
    let root_meta = std::fs::symlink_metadata(root).map_err(|e| format!("couldn't check {} ({e})", root.display()))?;
    if root_meta.file_type().is_symlink() {
        return Err("the install tree root is a symlink".into());
    }
    // No component between `root` and `bin` may be a symlink.
    let rel = bin.strip_prefix(root).map_err(|_| "the app binary isn't inside the install tree".to_string())?;
    let mut here = root.to_path_buf();
    for part in rel.components() {
        here.push(part);
        let meta = std::fs::symlink_metadata(&here).map_err(|e| format!("couldn't check {} ({e})", here.display()))?;
        if meta.file_type().is_symlink() {
            return Err("the download's app binary escapes the install tree through a symlink".into());
        }
    }
    // The final component is a verified non-symlink regular file inside the launcher's own
    // apps folder, so changing its mode cannot reach anything outside the tree.
    if !here.metadata().map_err(|e| e.to_string())?.file_type().is_file() {
        return Err("the download's app binary isn't a regular file".into());
    }
    // Verified non-symlink regular file inside the launcher's apps folder; the app binary must
    // be executable and 0o755 is not group/world-writable.
    std::fs::set_permissions(bin, std::fs::Permissions::from_mode(0o755)).map_err(|e| format!("couldn't make {} runnable ({e})", bin.display())) // NOSONAR
}

/// Removes a tree the launcher unpacked in [`install_tree`], keeping the app's `home/`: the
/// settings and projects in it are the user's, not the installer's. Only the two folders the
/// launcher put there are removed, and only inside the launcher's own apps folder.
pub fn remove_tree(app: &App, paths: &Paths) -> Result<(), String> {
    let root = paths.apps().join(app.id);
    let mut removed = false;
    for dir in ["bin", "share"] {
        let path = root.join(dir);
        if path.starts_with(paths.apps()) && path.is_dir() {
            std::fs::remove_dir_all(&path).map_err(|e| format!("couldn't remove {} ({e})", path.display()))?;
            removed = true;
        }
    }
    if removed { Ok(()) } else { Err(format!("{} isn't installed in this folder", app.name)) }
}

/// Where menu entries and icons go: `$XDG_DATA_HOME`, else `~/.local/share`. Inside the
/// launcher's own Flatpak that variable points into the sandbox, so the host's is used.
pub fn host_data_dir() -> Option<PathBuf> {
    crate::folders::host_data_local_dir()
}

/// The app's 128 px icon, as bundled in `assets/app-icons`.
fn icon_png(app: &App) -> Option<&'static [u8]> {
    app.icon_png
}

fn desktop_path(data: &Path, app: &App) -> PathBuf {
    data.join("applications").join(format!("{}.desktop", app.bundle_id()))
}

fn icon_path(data: &Path, app: &App) -> PathBuf {
    data.join("icons/hicolor/128x128/apps").join(format!("{}.png", app.bundle_id()))
}

/// Adds `appimage` to the desktop's menu. Best effort: a failure here never fails the
/// install. Returns the files written, for the record.
pub fn integrate(app: &App, appimage: &Path, replaced: &[PathBuf], previous: Option<&Record>) -> Vec<PathBuf> {
    match host_data_dir() {
        Some(data) => integrate_into(&data, app, appimage, replaced, previous),
        None => Vec::new(),
    }
}

/// [`integrate`] into the data folder `data`. Only writes over files the launcher wrote
/// before: its own marked menu entry, an entry pointing at a copy this install replaced, and
/// an icon listed in `previous`.
pub(crate) fn integrate_into(data: &Path, app: &App, appimage: &Path, replaced: &[PathBuf], previous: Option<&Record>) -> Vec<PathBuf> {
    let ours_before = |p: &Path| previous.is_some_and(|r| r.files.iter().any(|f| f == p));
    let mut written = Vec::new();
    let icon = icon_path(data, app);
    let has_icon = match icon_png(app) {
        Some(png) if !icon.exists() || ours_before(&icon) => match crate::paths::write_atomic(&icon, png) {
            Ok(()) => {
                written.push(icon.clone());
                true
            }
            Err(e) => {
                log::warn!("{}: couldn't install the menu icon: {e}", app.name);
                false
            }
        },
        // Someone else's icon under the app's id (the app's own AppImage puts one there).
        _ => icon.is_file(),
    };
    let Some(text) = crate::desktop_entry::render(app, appimage, has_icon) else {
        log::warn!("{}: {} can't be written into a menu entry; skipping it", app.name, appimage.display());
        return written;
    };
    let desktop = desktop_path(data, app);
    let replace = match crate::paths::read_regular_text(&desktop, crate::desktop_entry::LIMIT) {
        Ok(old) => {
            crate::desktop_entry::is_ours(&old)
                || crate::desktop_entry::exec_program(&old).is_some_and(|p| Path::new(&p) == appimage || replaced.iter().any(|r| r == Path::new(&p)))
        }
        Err(_) => !desktop.exists(),
    };
    if !replace {
        log::info!("{}: leaving the existing menu entry {} alone", app.name, desktop.display());
        return written;
    }
    match crate::paths::write_atomic(&desktop, text.as_bytes()) {
        Ok(()) => written.push(desktop),
        Err(e) => log::warn!("{}: couldn't add the menu entry: {e}", app.name),
    }
    written
}

/// Takes away what [`integrate`] added for the removed AppImage `appimage`.
pub fn unintegrate(app: &App, appimage: &Path, record: Option<&Record>) {
    if let Some(data) = host_data_dir() {
        unintegrate_from(&data, app, appimage, record);
    }
}

/// [`unintegrate`] from the data folder `data`: the menu entry when it runs the removed copy,
/// or when the launcher wrote it and what it runs is gone; the icon only when the
/// launcher's record lists it.
pub(crate) fn unintegrate_from(data: &Path, app: &App, appimage: &Path, record: Option<&Record>) {
    let desktop = desktop_path(data, app);
    if let Ok(text) = crate::paths::read_regular_text(&desktop, crate::desktop_entry::LIMIT) {
        let program = crate::desktop_entry::exec_program(&text).map(PathBuf::from);
        let runs_removed = program.as_deref() == Some(appimage);
        let ours_and_dangling = crate::desktop_entry::is_ours(&text) && program.is_none_or(|p| !p.exists());
        if runs_removed || ours_and_dangling {
            let _ = std::fs::remove_file(&desktop);
        }
    }
    let icon = icon_path(data, app);
    if record.is_some_and(|r| r.files.contains(&icon)) {
        let _ = std::fs::remove_file(&icon);
    }
}
