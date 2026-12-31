//! How this copy of the app was packaged, and what its sandbox lets it do.

use serde::Serialize;

use super::probe::{Os, Probe, under};

/// The kind of package this copy of the app came in, told from where it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum PackageKind {
    /// Windows: in a folder that installers use (`Program Files`, or `Programs` in the user's local app data).
    Installer,
    /// Windows: a copy with `portable.txt` beside it.
    Portable,
    /// Windows: a package of the system's app store format.
    StorePackage,
    /// Windows: a copy that Scoop installed.
    Scoop,
    /// macOS: an app bundle.
    AppBundle,
    /// macOS: an app bundle that the system runs from a read-only copy, because it was not moved after the download.
    TranslocatedAppBundle,
    /// macOS: an app bundle with a receipt of the Mac App Store.
    AppStore,
    /// Linux: a Flatpak.
    Flatpak,
    /// Linux: a Snap.
    Snap,
    /// Linux: an AppImage.
    AppImage,
    /// Linux: in a system folder of a distribution with deb packages.
    Deb,
    /// Linux: in a system folder of a distribution with rpm packages.
    Rpm,
    /// Linux: in a system folder of Arch Linux or a distribution made from it.
    ArchPackage,
    /// Linux: in a system folder of another distribution.
    SystemPackage,
    /// Linux and macOS: in the store of Nix or Guix.
    Nix,
    /// Linux and macOS: installed by Homebrew.
    Homebrew,
    /// In the output folder of a build.
    OwnBuild,
    /// In any other folder.
    Folder,
}

/// The package kind of the running executable; `None` when its place is not known.
pub(super) fn kind(os: Os, probe: &dyn Probe) -> Option<PackageKind> {
    if os == Os::Linux && probe.exists("/.flatpak-info") {
        return Some(PackageKind::Flatpak);
    }
    let exe = probe.exe()?;
    let exe = if os == Os::Windows { exe.replace('\\', "/") } else { exe };
    Some(match os {
        Os::Linux => linux(&exe, probe),
        Os::Mac => mac(&exe, probe),
        Os::Windows => windows(&exe, probe),
    })
}

fn linux(exe: &str, probe: &dyn Probe) -> PackageKind {
    // `SNAP` and `APPDIR` pass to every program that a Snap or an AppImage starts, so they count only for an
    // executable inside the folder that they name.
    let inside = |name: &str| probe.var(name).is_some_and(|dir| under(exe, &dir));
    if inside("SNAP") || under(exe, "/snap") || under(exe, "/var/lib/snapd/snap") {
        PackageKind::Snap
    } else if inside("APPDIR") {
        PackageKind::AppImage
    } else if let Some(kind) = store_or_build(exe, probe) {
        kind
    } else if !under(exe, "/usr/local") && ["/usr", "/opt", "/bin", "/sbin"].iter().any(|dir| under(exe, dir)) {
        let release = if probe.exists("/etc/os-release") { "/etc/os-release" } else { "/usr/lib/os-release" };
        distribution(&probe.read(release).unwrap_or_default())
    } else {
        PackageKind::Folder
    }
}

fn mac(exe: &str, probe: &dyn Probe) -> PackageKind {
    if let Some((bundle, _)) = exe.split_once(".app/Contents/") {
        if exe.contains("/AppTranslocation/") {
            PackageKind::TranslocatedAppBundle
        } else if probe.exists(&format!("{bundle}.app/Contents/_MASReceipt/receipt")) {
            PackageKind::AppStore
        } else {
            PackageKind::AppBundle
        }
    } else {
        store_or_build(exe, probe).unwrap_or(PackageKind::Folder)
    }
}

fn windows(exe: &str, probe: &dyn Probe) -> PackageKind {
    let folder = exe.rsplit_once('/').map_or("", |(folder, _)| folder);
    if probe.exists(&format!("{folder}/portable.txt")) {
        return PackageKind::Portable;
    }
    let lower = exe.to_lowercase();
    let programs = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"].map(|name| probe.var(name));
    let local = probe.var("LOCALAPPDATA").map(|dir| format!("{dir}/Programs"));
    let installed = |dir: String| under(&lower, &dir.replace('\\', "/").to_lowercase());
    if lower.contains("/windowsapps/") {
        PackageKind::StorePackage
    } else if lower.contains("/scoop/apps/") {
        PackageKind::Scoop
    } else if programs.into_iter().flatten().chain(local).any(installed) {
        PackageKind::Installer
    } else {
        store_or_build(exe, probe).unwrap_or(PackageKind::Folder)
    }
}

/// A place that means the same on every system: a package store or the output folder of Cargo.
fn store_or_build(exe: &str, probe: &dyn Probe) -> Option<PackageKind> {
    if under(exe, "/nix/store") || under(exe, "/gnu/store") {
        return Some(PackageKind::Nix);
    }
    if under(exe, "/opt/homebrew") || exe.contains("/Cellar/") || exe.contains("/.linuxbrew/") {
        return Some(PackageKind::Homebrew);
    }
    let folder = exe.rsplit_once('/')?.0;
    let mut parts = folder.split('/').rev();
    let profile = matches!(parts.next(), Some("debug" | "release"));
    let built = (profile && parts.any(|part| part == "target")) || probe.exists(&format!("{folder}/.cargo-lock"));
    built.then_some(PackageKind::OwnBuild)
}

/// The package format of the distribution that `os_release` describes.
fn distribution(os_release: &str) -> PackageKind {
    let ids: Vec<&str> = os_release
        .lines()
        .filter_map(|line| line.strip_prefix("ID=").or_else(|| line.strip_prefix("ID_LIKE=")))
        .flat_map(|value| value.trim().trim_matches(['"', '\'']).split_whitespace())
        .collect();
    let any = |names: &[&str]| ids.iter().any(|id| names.contains(id));
    if any(&["debian", "ubuntu"]) {
        PackageKind::Deb
    } else if any(&["fedora", "rhel", "centos", "suse", "opensuse"]) || ids.iter().any(|id| id.starts_with("opensuse-")) {
        PackageKind::Rpm
    } else if any(&["arch"]) {
        PackageKind::ArchPackage
    } else {
        PackageKind::SystemPackage
    }
}

/// The sharing, sockets, devices and folder permissions in `/.flatpak-info`.
/// Reports private paths as `other folder` or `part of` a known folder. Exclusions start with `not`.
pub(super) fn flatpak_permissions(info: &str) -> Vec<String> {
    const KNOWN: [&str; 17] = [
        "network",
        "ipc",
        "x11",
        "fallback-x11",
        "wayland",
        "pulseaudio",
        "cups",
        "session-bus",
        "system-bus",
        "ssh-auth",
        "gpg-agent",
        "pcsc",
        "dri",
        "input",
        "usb",
        "shm",
        "all",
    ];
    let mut section = "";
    let mut list: Vec<String> = Vec::new();
    for line in info.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line;
        } else if section == "[Context]"
            && let Some((key, values)) = line.split_once('=')
        {
            for value in split_key_file_list(values).map(str::trim).filter(|value| !value.is_empty()) {
                let name = match key {
                    "filesystems" => Some(folder_permission(value)),
                    "shared" | "sockets" | "devices" => KNOWN.contains(&value).then(|| value.to_owned()),
                    _ => None,
                };
                if let Some(entry) = name.map(|name| format!("{key}: {name}"))
                    && !list.contains(&entry)
                {
                    list.push(entry);
                }
            }
        }
    }
    list
}

/// Splits a key file list at unescaped semicolons.
fn split_key_file_list(values: &str) -> impl Iterator<Item = &str> {
    let mut escaped = false;
    values.split(move |ch| {
        if std::mem::take(&mut escaped) {
            return false;
        }
        escaped = ch == '\\';
        ch == ';'
    })
}

/// A folder permission with private paths hidden and `!` written as `not`.
fn folder_permission(value: &str) -> String {
    const FOLDERS: [&str; 16] = [
        "host",
        "host-os",
        "host-etc",
        "home",
        "xdg-desktop",
        "xdg-documents",
        "xdg-download",
        "xdg-music",
        "xdg-pictures",
        "xdg-public-share",
        "xdg-videos",
        "xdg-templates",
        "xdg-config",
        "xdg-cache",
        "xdg-data",
        "xdg-run",
    ];
    let (prefix, value) = value.strip_prefix('!').map_or(("", value), |folder| ("not ", folder));
    let (folder, access) = match value.rsplit_once(':') {
        Some((folder, access @ ("ro" | "rw" | "create"))) => (folder, Some(access)),
        _ => (value, None),
    };
    let (base, inner) = folder.split_once('/').map_or((folder, ""), |(base, inner)| (base, inner));
    let base = if base == "~" { "home" } else { base };
    let name = match FOLDERS.iter().find(|known| **known == base) {
        Some(known) if inner.is_empty() => (*known).to_owned(),
        Some(known) => format!("part of {known}"),
        None => "other folder".to_owned(),
    };
    match access {
        Some(access) => format!("{prefix}{name} ({access})"),
        None => format!("{prefix}{name}"),
    }
}

/// Finds missing printing programs by searching only the absolute folders in `PATH`.
pub(super) fn missing_programs(probe: &dyn Probe) -> Vec<&'static str> {
    let path = probe.var("PATH").unwrap_or_default();
    let has = |program: &str| path.split(':').any(|dir| dir.starts_with('/') && probe.is_program(&format!("{dir}/{program}")));
    ["lp", "lpstat", "lpoptions"].into_iter().filter(|program| !has(program)).collect()
}
