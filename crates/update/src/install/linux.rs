//! Linux installs: distro packages, Flatpak launcher tarball and AppImage.

use std::ffi::{OsStr, OsString};
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use crate::distro;
use crate::protocol::CANCELLED;
use crate::version::{self, Version};

use super::{
    App, INSTALLER, InstallSource, Installed, JobPhase, PackageKind, Path, PathBuf, Paths, Record, SHARED_CALL, SYSTEM_BIN_DIRS, Stop, cancelled,
    find_in, kill_on_cancel, pkexec, process, root_outcome, run_as_root, swap_into_place, tree, turn,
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

/// Runs `command target` as root. Jobs waiting for the same command go into one call
/// (`apt-get install a.deb b.deb`), so the password is asked for once.
fn as_root(root: &Root<'_>, command: &[&str], target: &OsStr, stop: &Stop, phase: &mut dyn FnMut(JobPhase), working: JobPhase) -> Result<(), String> {
    let command = command.iter().map(OsString::from).collect();
    root.queue.batched(command, target.to_os_string(), &cancelled(stop), &mut turn(phase, working), &|command, targets| {
        let args: Vec<&OsStr> = command.iter().chain(targets).map(OsString::as_os_str).collect();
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
        PackageKind::Rpm if system_tool("zypper").is_some() => Some(&["zypper", "--non-interactive", "install", "--allow-unsigned-rpm"]),
        PackageKind::Rpm => Some(&["rpm", "-U", "--replacepkgs"]),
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

/// Program prefix for a system-wide bundle reinstall. Inside the sandbox the host runs it,
/// because this process cannot see the host's `pkexec` or write `/var/lib/flatpak`.
pub(crate) fn system_bundle_prefix(in_sandbox: bool) -> &'static [&'static str] {
    if in_sandbox { &["flatpak-spawn", "--host", "pkexec", "/usr/bin/flatpak"] } else { &["pkexec", "/usr/bin/flatpak"] }
}

fn system_bundle_command(file: &Path) -> Result<std::process::Command, String> {
    if !process::in_sandbox() && pkexec().is_none() {
        return Err("installing system-wide needs polkit (pkexec), which isn't installed".into());
    }
    let prefix = system_bundle_prefix(process::in_sandbox());
    let Some((program, rest)) = prefix.split_first() else {
        return Err("couldn't start Flatpak".into());
    };
    let mut cmd = process::command(*program);
    cmd.args(rest);
    cmd.args(flatpak_bundle_flags(true));
    cmd.arg(file);
    Ok(cmd)
}

pub(crate) fn flatpak_bundle_error(output: &std::process::Output) -> Result<(), String> {
    if output.status.success() {
        return Ok(());
    }
    // pkexec's own outcomes: the password prompt was dismissed, or no permission was given.
    if matches!(output.status.code(), Some(126 | 127)) {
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
pub(crate) fn update_flatpak_bundle(file: &Path, id: &str, system: bool, stop: &Stop, phase: &mut dyn FnMut(JobPhase)) -> Result<(), String> {
    update_flatpak_bundle_via(&SYSTEM, file, id, system, stop, phase)
}

/// An app never uninstalls itself here: its download goes after this, so a failed install would
/// leave nothing. "Already installed" means an earlier update landed and never restarted.
pub(crate) fn update_flatpak_bundle_via(
    root: &Root<'_>,
    file: &Path,
    id: &str,
    system: bool,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
) -> Result<(), String> {
    match install_flatpak_bundle_via(root, file, None, system, stop, phase) {
        Err(e) if already_installed(&e, id) => {
            log::info!("{id} is already installed: only the restart is left");
            Ok(())
        }
        result => result,
    }
}

/// Installs a downloaded `.flatpak` bundle. `bundle` is the app id it holds, for a per-user install
/// that may uninstall that app first.
fn install_flatpak_bundle_via(
    root: &Root<'_>,
    file: &Path,
    bundle: Option<&str>,
    system: bool,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
) -> Result<(), String> {
    let install_one = || {
        log::info!("executing flatpak install --reinstall --bundle for {}", file.display());
        let mut cmd = if system {
            system_bundle_command(file)?
        } else {
            // The C locale keeps the "already installed" error below readable.
            let mut cmd = (root.flatpak)();
            cmd.args(flatpak_bundle_flags(false));
            cmd.arg(file);
            cmd
        };
        let output = cmd.output().map_err(|e| format!("couldn't start Flatpak ({e})"))?;
        if output.status.success() {
            log::info!("flatpak install succeeded for {}", file.display());
        }
        flatpak_bundle_error(&output)
    };
    // Inside the queue: an uninstall racing another bundle install can drop its remote.
    let install = || {
        let result = install_one();
        match bundle {
            Some(id) if result.as_ref().is_err_and(|e| already_installed(e, id)) && reinstall_by_hand(root) => {
                log::info!("{id} is already installed and this Flatpak can't reinstall a bundle: uninstalling it first");
                // No `--delete-data`: the app's files stay for the next install.
                if !(root.flatpak)().args(["uninstall", "--user", "-y", "--noninteractive", id]).status().is_ok_and(|s| s.success()) {
                    log::warn!("couldn't uninstall {id} to install its bundle again");
                    return result;
                }
                install_one()
                    .map_err(|e| format!("{e} (It was uninstalled first. Its data is kept, and Install tries again with the same download.)"))
            }
            _ => result,
        }
    };
    root.queue.alone(&cancelled(stop), &mut turn(phase, JobPhase::Installing), install).unwrap_or(Err(CANCELLED.into()))
}

/// Moves a per-user Flatpak bundle install onto the ArtCraft remote ([`crate::repo`]), when
/// the remote has exactly `expected`. `Ok(false)`: not moved, and nothing changed, so the
/// downloaded bundle goes in as before. A system-wide install needs root to add the remote and
/// goes through [`update_system_flatpak`] instead, once its bundle is downloaded.
pub fn migrate_bundle_to_oci(app: &App, installed: &Installed, expected: &super::version::Version, stop: &Stop) -> Result<bool, String> {
    if installed.source != InstallSource::Flatpak || installed.externally_managed || installed.installation.as_deref() != Some("user") {
        return Ok(false);
    }
    // Only bundle-created origins qualify; never redirect another repository's install.
    if !installed.origin.as_deref().is_some_and(|origin| origin.ends_with("-origin")) {
        return Ok(false);
    }
    let id = installed.package.as_deref().ok_or("Flatpak installation has no package ID")?;
    migrate_user_bundle(app, id, expected, stop)
}

/// [`migrate_bundle_to_oci`] for the per-user install of `id`, known to come from a bundle.
pub fn migrate_user_bundle(app: &App, id: &str, expected: &super::version::Version, stop: &Stop) -> Result<bool, String> {
    if !app.repo.starts_with("storytold/") || !crate::repo::allowed("flatpak") {
        return Ok(false);
    }
    let scope = "--user";
    // `cancellable` is false for steps that must not stop part-way: killing flatpak-spawn
    // doesn't wait for the host transaction, and `--reinstall` removes the old ref first.
    let flatpak = |args: &[&str], cancellable: bool| -> Result<String, String> {
        let mut cmd = if process::in_sandbox() {
            let mut cmd = process::command("flatpak-spawn");
            cmd.args(["--host", "--watch-bus", "flatpak"]);
            cmd
        } else {
            process::command("flatpak")
        };
        cmd.arg(scope).args(args);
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
    if !run(&["info", "--show-origin", id]).is_ok_and(|origin| origin.trim().ends_with("-origin")) {
        return Ok(false);
    }
    let reference = run(&["info", "--show-ref", id])?;
    let reference = reference.trim();
    if !reference.starts_with(&format!("app/{id}/")) || !reference.ends_with("/stable") {
        return Ok(false);
    }
    let remotes = run(&["remotes", "--show-disabled", "--columns=name,url"])?;
    let found = remotes.lines().find_map(|line| {
        let (name, _) = line.split_once('\t')?;
        crate::packages::is_artcraft_remote(name, line).then(|| name.to_string())
    });
    let added = found.is_none();
    let remote = match found {
        Some(remote) => remote,
        None => {
            if remotes.lines().any(|line| line.split('\t').next() == Some(crate::repo::FLATPAK_REMOTE)) {
                return Err("The artcraft-oci remote points to a different repository".into());
            }
            // From the built-in descriptor, so the key it trusts isn't fetched. Another app's
            // migration may add the remote first; the URL is checked below.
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
            run(&["remote-add", "--if-not-exists", "--from", crate::repo::FLATPAK_REMOTE, &descriptor])?;
            crate::repo::FLATPAK_REMOTE.to_string()
        }
    };
    let switch = || -> Result<bool, String> {
        if added {
            let remotes = run(&["remotes", "--show-disabled", "--columns=name,url"])?;
            if !crate::packages::is_artcraft_remote(&remote, &remotes) {
                return Err("The ArtCraft OCI descriptor configured an unexpected repository".into());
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
        stop.check()?;
        if let Err(e) = flatpak(&["install", "--reinstall", "-y", "--noninteractive", &remote, reference], false) {
            // The bundle origin has no repository to restore from, so point at the bundle itself.
            if flatpak(&["info", id], false).is_err() {
                return Err(format!("{e}. {} is no longer installed; reinstall it from the .flatpak bundle at {}", app.name, app.releases_url()));
            }
            return Err(e);
        }
        if !flatpak(&["info", "--show-commit", id], false)?.trim().starts_with(commit) {
            return Err("The Flatpak release changed during installation".into());
        }
        let origin = flatpak(&["info", "--show-origin", id], false)?;
        if origin.trim() != remote {
            return Err("Flatpak did not switch the installed app to the ArtCraft OCI remote".into());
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

/// Puts a downloaded bundle's release in place on the system-wide (`--system`) or a named
/// (`--installation=…`) installation of `id`, and moves the app onto the ArtCraft remote when
/// that has `version` ([`crate::repo::SYSTEM_FLATPAK_SCRIPT`]). Flatpak's system helper won't add
/// the remote, so the whole step runs as root through `pkexec`: one password prompt, whichever
/// way it goes. `Ok(true)`: the app now updates from the remote; `Ok(false)`: the bundle went in.
pub fn update_system_flatpak(
    installation: &str,
    id: &str,
    version: &Version,
    bundle: &Path,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
) -> Result<bool, String> {
    let reference = process::capture_flatpak(&["info", installation, "--show-ref", id], Duration::from_secs(10)).unwrap_or_default();
    let sandbox = process::in_sandbox();
    let (program, flatpak): (PathBuf, PathBuf) = if sandbox {
        ("flatpak-spawn".into(), "/usr/bin/flatpak".into())
    } else {
        (
            pkexec().ok_or("installing system-wide needs polkit (pkexec), which isn't installed")?,
            system_tool("flatpak").ok_or("this system has no flatpak to install a bundle with")?,
        )
    };
    // An empty version makes the script install the bundle without trying the remote.
    let version = if crate::repo::allowed("flatpak") { version.to_string() } else { String::new() };
    let script = system_flatpak_args(sandbox, &flatpak, installation, reference.trim(), &version, bundle, id);
    let run = || {
        log::info!("{id}: moving the {installation} install onto the ArtCraft remote, or else installing {}", bundle.display());
        let output = process::command(&program).args(&script).output().map_err(|e| format!("couldn't start Flatpak ({e})"))?;
        flatpak_bundle_error(&output)?;
        let migrated = String::from_utf8_lossy(&output.stdout).lines().any(|line| line == "ARTCRAFT-MIGRATED");
        log::info!("{id}: {}", if migrated { "now updates from the ArtCraft remote" } else { "bundle installed" });
        Ok(migrated)
    };
    SYSTEM.queue.alone(&cancelled(stop), &mut turn(phase, JobPhase::Installing), run).unwrap_or(Err(CANCELLED.into()))
}

/// The arguments after the program (`flatpak-spawn` in the sandbox, `pkexec` outside) that run
/// [`crate::repo::SYSTEM_FLATPAK_SCRIPT`] as root.
pub(crate) fn system_flatpak_args(
    sandbox: bool,
    flatpak: &Path,
    installation: &str,
    reference: &str,
    version: &str,
    bundle: &Path,
    id: &str,
) -> Vec<OsString> {
    let host: &[&str] = if sandbox { &["--host", "pkexec"] } else { &[] };
    host.iter()
        .map(OsString::from)
        .chain(["/bin/sh", "-c", crate::repo::SYSTEM_FLATPAK_SCRIPT, "sh", crate::repo::SYSTEM_FLATPAK_SCRIPT].map(OsString::from))
        .chain([flatpak.as_os_str().to_owned(), installation.into(), reference.into(), version.into(), bundle.as_os_str().to_owned(), id.into()])
        .collect()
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
    // watch-bus also terminates the host command if the sandbox proxy exits.
    let mut cmd = if process::in_sandbox() {
        let mut command = process::command("flatpak-spawn");
        command.args(["--host", "--watch-bus", "flatpak"]);
        command
    } else {
        process::command("flatpak")
    };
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

/// Installs (or upgrades) a downloaded package with the system's own tools. `bundle` is the app
/// id a Flatpak bundle holds.
pub fn install_package(kind: PackageKind, file: &Path, bundle: Option<&str>, stop: &Stop, phase: &mut dyn FnMut(JobPhase)) -> Result<(), String> {
    if kind == PackageKind::Deb && system_tool("apt-get").is_none() {
        return Err("this system has no apt-get to install a Debian package with".into());
    }
    if kind == PackageKind::ArchPkg && system_tool("pacman").is_none() {
        return Err("this system has no pacman to install an Arch package with".into());
    }
    install_package_via(&SYSTEM, kind, file, bundle, stop, phase)
}

/// [`install_package`] through `root` in place of the installer's queue and `pkexec`.
pub fn install_package_via(
    root: &Root<'_>,
    kind: PackageKind,
    file: &Path,
    bundle: Option<&str>,
    stop: &Stop,
    phase: &mut dyn FnMut(JobPhase),
) -> Result<(), String> {
    let f = file.as_os_str();
    if let Some(command) = install_command(kind) {
        let command = repo_install_command(kind, &self_hold(kind, bundle), command);
        let command: Vec<&str> = command.iter().map(String::as_str).collect();
        return as_root(root, &command, f, stop, phase, JobPhase::Installing);
    }
    match kind {
        PackageKind::Flatpak => install_flatpak_bundle_via(root, file, bundle, false, stop, phase),
        other => Err(format!("{} isn't a system package", other.label())),
    }
}

/// The hold for a package Craft installs itself (an app updating itself): only a stable release
/// updates itself, so a hold Craft made earlier is released.
fn self_hold(kind: PackageKind, bundle: Option<&str>) -> crate::repo::Hold {
    let package = match kind {
        // Release Arch packages carry the bundle id; deb and rpm carry the app id.
        PackageKind::ArchPkg => bundle.map(str::to_string),
        _ => bundle.and_then(|id| id.strip_prefix("ai.storyteller.")).map(str::to_string),
    };
    crate::repo::Hold { package: package.unwrap_or_default(), keep: false }
}

/// `command` with its program as an absolute path, followed in the same root call by adding the
/// ArtCraft repository for `kind` ([`crate::repo`]), so the system's own updates keep the app
/// current from then on, with `hold` applied. A program not found in the system directories stays
/// as it is, for the root call to report.
pub fn repo_install_command(kind: PackageKind, hold: &crate::repo::Hold, command: &[&str]) -> Vec<String> {
    let mut command: Vec<String> = command.iter().map(|arg| (*arg).to_string()).collect();
    if let Some(program) = command.first_mut()
        && let Some(path) = system_tool(program)
    {
        *program = path.to_string_lossy().into_owned();
    }
    crate::repo::wrap(kind, hold, command)
}

/// Removes the app's system package with the tools of the package manager that installed it.
pub fn remove_package(app: &App, installed: &Installed, stop: &Stop, phase: &mut dyn FnMut(JobPhase)) -> Result<(), String> {
    let mut remove = |command: &[&str], package: &str| as_root(&SYSTEM, command, OsStr::new(package), stop, phase, JobPhase::Removing);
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
            let user = process::flatpak_command().args(["uninstall", "--user", "-y", "--noninteractive", &id]).status();
            if user.is_ok_and(|s| s.success()) {
                return Ok(());
            }
            if process::in_sandbox() {
                let system = process::flatpak_command().args(["uninstall", "--system", "-y", "--noninteractive", &id]).status();
                if system.is_ok_and(|s| s.success()) {
                    return Ok(());
                }
                return Err(format!("couldn't uninstall {id}"));
            }
            remove(&["flatpak", "uninstall", "--system", "-y", "--noninteractive"], &id)
        }
        other => Err(format!("{} isn't a system package", other.label())),
    }
}

/// Puts the AppImage `file` in place as `name`, in `destination` or the AppImage folder, made
/// executable. It writes over a file of that name only when `replace` or when `previous` records
/// it, and removes the earlier AppImage `previous` records elsewhere. Returns the path it wrote
/// and the files it removed.
pub fn install_appimage(
    file: &Path,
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
    std::fs::copy(file, &partial).map_err(|e| format!("couldn't copy the AppImage ({e})"))?;
    // The AppImage is the program the user just installed and must be executable; 0o755 is
    // not group/world-writable.
    std::fs::set_permissions(&partial, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?; // NOSONAR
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
/// update leaves the app's own `home/` beside them untouched.
pub fn install_tree(app: &App, file: &Path, paths: &Paths) -> Result<PathBuf, String> {
    let staged = paths.cache.join(format!("{}.new", app.id));
    let result = unpack_tree(app, file, &staged, paths);
    let _ = std::fs::remove_dir_all(&staged);
    result
}

fn unpack_tree(app: &App, file: &Path, staged: &Path, paths: &Paths) -> Result<PathBuf, String> {
    let tree = tree::unpack(app, file, staged)?;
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
    let replace = match std::fs::read_to_string(&desktop) {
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
    if let Ok(text) = std::fs::read_to_string(&desktop) {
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
