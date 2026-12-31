//! The kind of place that a file or folder is in, without its name.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// The kind of place a folder is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum Place {
    /// A drive of this computer.
    Local,
    /// A removable drive. On macOS every local volume under `/Volumes` counts as one.
    Removable,
    /// A network share, or a folder that the host shares with a virtual machine.
    Network,
    /// A folder that a cloud service keeps in step, told from its file system or from the usual name of the folder.
    Cloud,
    /// A file that the desktop portal hands to a sandboxed app.
    Portal,
    /// Memory.
    Memory,
}

/// What is known about the place of a file or folder. It holds no path and no name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct FolderFacts {
    /// The kind of place, omitted when unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    /// The file system; `other` for one that is not in the list of known names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_system: Option<&'static str>,
    /// Whether the volume is read-only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_only: Option<bool>,
    /// The space that the user can still fill, in MiB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub free_mib: Option<u64>,
    /// Whether the requested content is not on this computer yet (Windows and macOS).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_downloaded: Option<bool>,
    /// Whether the system denied even a look at the file or folder.
    pub access_denied: bool,
}

/// The volume that holds a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Volume {
    pub(super) place: Option<Place>,
    pub(super) file_system: Option<&'static str>,
    pub(super) read_only: Option<bool>,
    pub(super) free_bytes: Option<u64>,
}

/// The facts about `path`, or about the nearest folder above it that exists. A link on the way whose target is missing leaves
/// the volume unknown, since the folder of the link can be on another one. This can wait for as long as a network share or a
/// drive needs.
pub(super) fn read(path: &Path) -> Option<FolderFacts> {
    #[cfg(windows)]
    let _quiet = craft_win32::volume::NoPrompts::for_current_thread();
    let path = std::path::absolute(path).ok()?;
    // Without a separator at the end, which would make the system follow a link there and refuse a file.
    let path = path.components().as_path();
    let mut existing = path;
    // Any other error, such as that of a share that is gone, belongs to the volume that has the path.
    let metadata = loop {
        match std::fs::metadata(existing) {
            Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) && !is_link(existing) => {
                existing = existing.parent()?;
            }
            answer => break answer,
        }
    };
    let access_denied = metadata.as_ref().is_err_and(|error| error.kind() == ErrorKind::PermissionDenied);
    let not_downloaded = metadata.as_ref().ok().filter(|_| existing == path).and_then(not_downloaded);
    let real = resolved(existing);
    let is_file = metadata.is_ok_and(|metadata| metadata.is_file());
    // The name of a file says nothing about the folder that it is in.
    let folder = |path| if is_file { Path::parent(path).unwrap_or(path) } else { path };
    folder_facts(real.as_deref().and_then(volume), folder(real.as_deref().unwrap_or(existing)), folder(existing), not_downloaded, access_denied)
}

/// `path` with its links followed as far as the system lets this app look, and the rest as it is given. `None` when the
/// part that cannot be followed starts with a link, whose target can be on another volume.
pub(super) fn resolved(path: &Path) -> Option<PathBuf> {
    for known in path.ancestors() {
        if let Ok(real) = std::fs::canonicalize(known) {
            let rest = path.strip_prefix(known).unwrap_or(Path::new(""));
            return Some(if rest.as_os_str().is_empty() { real } else { real.join(rest) });
        }
        if is_link(known) {
            return None;
        }
    }
    Some(path.to_path_buf())
}

/// Whether `path`, without a separator at its end, is itself a link, also one whose target is missing.
fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_symlink())
}

/// The facts from the volume and from the names of the path, as it is given and with its links followed. `None` when nothing is
/// known.
pub(super) fn folder_facts(
    volume: Option<Volume>,
    real: &Path,
    existing: &Path,
    not_downloaded: Option<bool>,
    access_denied: bool,
) -> Option<FolderFacts> {
    if volume.is_none() && !access_denied && not_downloaded.is_none() {
        return None;
    }
    let place = match volume.and_then(|volume| volume.place) {
        None | Some(Place::Local | Place::Removable) if in_cloud_folder(real) || in_cloud_folder(existing) => Some(Place::Cloud),
        place => place,
    };
    Some(FolderFacts {
        place,
        file_system: volume.and_then(|volume| volume.file_system),
        read_only: volume.and_then(|volume| volume.read_only),
        free_mib: volume.and_then(|volume| volume.free_bytes).map(|bytes| bytes >> 20),
        not_downloaded,
        access_denied,
    })
}

/// Whether a folder on the way to `path` has the usual name of a cloud service's folder.
pub(super) fn in_cloud_folder(path: &Path) -> bool {
    const NAMES: [&str; 9] =
        ["onedrive", "dropbox", "google drive", "googledrive", "icloud drive", "iclouddrive", "nextcloud", "owncloud", "box sync"];
    let parts: Vec<String> = path.components().map(|part| part.as_os_str().to_string_lossy().to_lowercase()).collect();
    // A second account adds to the name: `OneDrive - Company`, `Dropbox (Personal)`.
    let named = |part: &String| {
        NAMES.iter().any(|name| part.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with(" - ") || rest.starts_with(" (")))
    };
    parts.iter().any(named) || parts.windows(2).any(|pair| pair[0] == "library" && matches!(pair[1].as_str(), "cloudstorage" | "mobile documents"))
}

/// The name for a report and the place of the file system type `kind`; the name is `other` for an unknown one.
#[cfg(any(target_os = "linux", target_os = "macos", windows, test))]
pub(super) fn file_system(kind: &str) -> (&'static str, Option<Place>) {
    const LOCAL: [&str; 24] = [
        "ext2", "ext3", "ext4", "btrfs", "xfs", "zfs", "f2fs", "bcachefs", "vfat", "msdos", "fat", "fat32", "exfat", "ntfs", "ntfs3", "fuseblk",
        "refs", "apfs", "hfs", "hfsplus", "overlay", "squashfs", "iso9660", "udf",
    ];
    const NETWORK: [&str; 19] = [
        "nfs",
        "nfs4",
        "cifs",
        "smb3",
        "smbfs",
        "afpfs",
        "webdav",
        "davfs",
        "afs",
        "ceph",
        "9p",
        "virtiofs",
        "vboxsf",
        "vmhgfs",
        "prl_fs",
        "fuse.sshfs",
        "fuse.gvfsd-fuse",
        "fuse.glusterfs",
        "fuse.vmhgfs-fuse",
    ];
    const CLOUD: [&str; 4] = ["fuse.rclone", "fuse.google-drive-ocamlfuse", "fuse.onedriver", "fuse.s3fs"];
    const MEMORY: [&str; 2] = ["tmpfs", "ramfs"];
    let kind = kind.to_lowercase();
    let lists: [(&[&'static str], Place); 5] =
        [(&LOCAL, Place::Local), (&NETWORK, Place::Network), (&CLOUD, Place::Cloud), (&MEMORY, Place::Memory), (&["fuse.portal"], Place::Portal)];
    lists.into_iter().find_map(|(names, place)| names.iter().find(|name| **name == kind).map(|name| (*name, Some(place)))).unwrap_or(("other", None))
}

/// The mount of `path` in the text of `/proc/self/mountinfo`, with the device's number. `None` without a mount that holds it.
#[cfg(any(target_os = "linux", test))]
pub(super) fn linux_mount(mountinfo: &str, path: &str) -> Option<(Volume, String)> {
    let mounts: Vec<Mount> = mountinfo.lines().filter_map(Mount::parse).collect();
    let holds = |mount: &&Mount| mount.point == "/" || super::probe::under(path, &mount.point);
    let listed = |id: &str| mounts.iter().any(|mount| mount.id == id);
    // As the system does, go down from the root into the first mount on the way to `path`, and from that one into its own
    // mounts. A mount that a later one hides is a child of the mount that is left behind.
    let mut found =
        mounts.iter().filter(holds).filter(|mount| !listed(mount.parent) || mount.parent == mount.id).max_by_key(|mount| mount.point.len())?;
    for _ in 0..mounts.len() {
        let children = mounts.iter().filter(holds).filter(|mount| mount.parent == found.id && mount.id != found.id);
        let Some(next) = children.min_by_key(|mount| mount.point.len()) else { break };
        found = next;
    }
    let (file_system, place) = file_system(found.kind);
    let removable = place == Some(Place::Local) && ["/media", "/run/media"].iter().any(|dir| super::probe::under(&found.point, dir));
    let place = if removable { Some(Place::Removable) } else { place };
    Some((Volume { place, file_system: Some(file_system), read_only: Some(found.read_only), free_bytes: None }, found.device.to_owned()))
}

/// One line of `mountinfo`.
#[cfg(any(target_os = "linux", test))]
struct Mount<'a> {
    id: &'a str,
    parent: &'a str,
    device: &'a str,
    point: String,
    read_only: bool,
    kind: &'a str,
}

#[cfg(any(target_os = "linux", test))]
impl<'a> Mount<'a> {
    fn parse(line: &'a str) -> Option<Self> {
        // The fields after the sixth are optional and end with a lone `-`.
        let (mount, source) = line.split_once(" - ")?;
        let mount: Vec<&str> = mount.split(' ').collect();
        let source: Vec<&str> = source.split(' ').collect();
        let ([id, parent, device, _, point, options, ..], [kind, ..]) = (mount.as_slice(), source.as_slice()) else { return None };
        let read_only = [Some(options), source.get(2)].into_iter().flatten().any(|options| options.split(',').any(|option| option == "ro"));
        Some(Self { id, parent, device, point: unescaped(point), read_only, kind })
    }
}

/// A path of `mountinfo`, where a space, tab, line break and backslash are three octal digits after a backslash.
#[cfg(any(target_os = "linux", test))]
fn unescaped(text: &str) -> String {
    [("\\040", " "), ("\\011", "\t"), ("\\012", "\n"), ("\\134", "\\")]
        .into_iter()
        .fold(text.to_owned(), |text, (code, plain)| text.replace(code, plain))
}

#[cfg(target_os = "linux")]
fn volume(path: &Path) -> Option<Volume> {
    use super::probe::{Here, Probe as _};
    // Both texts have the same stand-in for bytes that are not UTF-8.
    let (mut volume, device) = linux_mount(&Here.read("/proc/self/mountinfo")?, &path.to_string_lossy())?;
    // A partition has no `removable` file; the drive in the folder above it has.
    let flag = ["removable", "../removable"].iter().find_map(|name| Here.read(&format!("/sys/dev/block/{device}/{name}")));
    if volume.place == Some(Place::Local) && flag.is_some_and(|flag| flag.trim() == "1") {
        volume.place = Some(Place::Removable);
    }
    volume.free_bytes = rustix::fs::statvfs(path).ok().map(|stat| stat.f_bavail.saturating_mul(stat.f_frsize));
    Some(volume)
}

#[cfg(target_os = "macos")]
fn volume(path: &Path) -> Option<Volume> {
    /// `MNT_RDONLY` and `MNT_LOCAL` of `sys/mount.h`.
    const READ_ONLY: u32 = 0x1;
    const LOCAL: u32 = 0x1000;
    let stat = rustix::fs::statfs(path).ok()?;
    let kind: Vec<u8> = stat.f_fstypename.iter().map(|&byte| byte as u8).take_while(|&byte| byte != 0).collect();
    let (file_system, place) = file_system(&String::from_utf8_lossy(&kind));
    let place = match place {
        None | Some(Place::Local) if stat.f_flags & LOCAL == 0 => Some(Place::Network),
        None | Some(Place::Local) if path.starts_with("/Volumes") => Some(Place::Removable),
        None => Some(Place::Local),
        place => place,
    };
    Some(Volume {
        place,
        file_system: Some(file_system),
        read_only: Some(stat.f_flags & READ_ONLY != 0),
        free_bytes: Some(stat.f_bavail.saturating_mul(u64::from(stat.f_bsize))),
    })
}

#[cfg(windows)]
fn volume(path: &Path) -> Option<Volume> {
    use craft_win32::volume::{Drive, of_path};
    let found = of_path(&path.to_string_lossy())?;
    let place = match found.drive {
        Drive::Network => Some(Place::Network),
        Drive::Removable => Some(Place::Removable),
        Drive::Memory => Some(Place::Memory),
        Drive::Fixed => Some(Place::Local),
        Drive::Unknown => None,
    };
    let file_system = found.file_system.map(|kind| file_system(&kind).0);
    Some(Volume { place, file_system, read_only: found.read_only, free_bytes: found.free_bytes })
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn volume(_path: &Path) -> Option<Volume> {
    None
}

/// Whether the system says that the content has to be downloaded before it can be read.
fn not_downloaded(metadata: &std::fs::Metadata) -> Option<bool> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        /// `FILE_ATTRIBUTE_OFFLINE`, `FILE_ATTRIBUTE_RECALL_ON_OPEN` and `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`.
        const ELSEWHERE: u32 = 0x1000 | 0x4_0000 | 0x40_0000;
        Some(metadata.file_attributes() & ELSEWHERE != 0)
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt as _;
        /// `SF_DATALESS` of `sys/stat.h`.
        const DATALESS: u32 = 0x4000_0000;
        Some(metadata.st_flags() & DATALESS != 0)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = metadata;
        None
    }
}
