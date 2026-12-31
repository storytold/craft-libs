//! What Windows tells about the volume behind a root folder. The calls can wait for as long as a network share needs.

use windows_sys::Win32::System::Diagnostics::Debug::{GetThreadErrorMode, SEM_FAILCRITICALERRORS, SetThreadErrorMode};
use winsafe::{self as w, co};

/// The kind of drive (`GetDriveType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drive {
    /// A drive that stays in the computer, and most external hard disks.
    Fixed,
    /// A removable drive or an optical disc.
    Removable,
    /// A network drive.
    Network,
    /// A RAM disk.
    Memory,
    /// Windows does not tell, or the root does not exist.
    Unknown,
}

/// The volume behind a root folder. It holds neither its name nor its serial number.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Volume {
    /// The kind of drive.
    pub drive: Drive,
    /// The file system, such as `NTFS`. `None` when the volume cannot be asked, as without a disc.
    pub file_system: Option<String>,
    /// Whether the volume is read-only. `None` as for `file_system`.
    pub read_only: Option<bool>,
    /// The bytes that this user can still write.
    pub free_bytes: Option<u64>,
}

/// The volume that holds `path`, which is absolute: the one that is mounted in the nearest folder, a drive or a network
/// share. `None` when Windows cannot tell the volume's root.
pub fn of_path(path: &str) -> Option<Volume> {
    let _quiet = NoPrompts::for_current_thread();
    let root = without_verbatim(&w::GetVolumePathName(path).ok()?);
    let mut volume = of_root(&root);
    if volume.drive == Drive::Unknown && root.starts_with(r"\\") && !root.starts_with(r"\\?\") {
        // A share that is gone.
        volume.drive = Drive::Network;
    }
    Some(volume)
}

/// Suppresses critical error prompts, such as requests to insert a disc.
/// Keep the guard on the thread that created it. Dropping it restores that thread's error mode.
#[must_use]
pub struct NoPrompts(Option<u32>, std::marker::PhantomData<*mut ()>);

impl NoPrompts {
    /// Suppresses prompts on the calling thread until the guard is dropped.
    pub fn for_current_thread() -> Self {
        // SAFETY: the call takes no pointer.
        let before = unsafe { GetThreadErrorMode() };
        // SAFETY: a null pointer means that the previous mode is not wanted.
        let set = unsafe { SetThreadErrorMode(before | SEM_FAILCRITICALERRORS, std::ptr::null_mut()) } != 0;
        Self(set.then_some(before), std::marker::PhantomData)
    }
}

impl Drop for NoPrompts {
    fn drop(&mut self) {
        if let Some(before) = self.0 {
            // SAFETY: a null pointer means that the previous mode is not wanted.
            unsafe { SetThreadErrorMode(before, std::ptr::null_mut()) };
        }
    }
}

/// `root` without the `\\?\` that a canonical path begins with, which `GetDriveType` may not take. A volume's own name
/// (`\\?\Volume{…}\`) stays.
fn without_verbatim(root: &str) -> String {
    match (root.strip_prefix(r"\\?\UNC\"), root.strip_prefix(r"\\?\")) {
        (Some(share), _) => format!(r"\\{share}"),
        (None, Some(drive)) if drive.as_bytes().get(1) == Some(&b':') => drive.to_owned(),
        _ => root.to_owned(),
    }
}

/// The volume of `root`, which ends with a backslash: `C:\` or `\\server\share\`.
fn of_root(root: &str) -> Volume {
    let drive = match w::GetDriveType(Some(root)) {
        co::DRIVE::FIXED => Drive::Fixed,
        co::DRIVE::REMOVABLE | co::DRIVE::CDROM => Drive::Removable,
        co::DRIVE::REMOTE => Drive::Network,
        co::DRIVE::RAMDISK => Drive::Memory,
        _ => Drive::Unknown,
    };
    let mut flags = co::FILE_VOL::default();
    let mut file_system = String::new();
    let answered = w::GetVolumeInformation(Some(root), None, None, None, Some(&mut flags), Some(&mut file_system)).is_ok();
    let mut free = 0;
    let free_bytes = w::GetDiskFreeSpaceEx(Some(root), Some(&mut free), None, None).is_ok().then_some(free);
    Volume {
        drive,
        file_system: answered.then_some(file_system).filter(|name| !name.is_empty()),
        read_only: answered.then(|| flags.has(co::FILE_VOL::READ_ONLY_VOLUME)),
        free_bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_drive_is_a_fixed_volume_that_can_be_written() {
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_owned());
        for path in [format!(r"{drive}\Windows"), format!(r"\\?\{drive}\Windows")] {
            let volume = of_path(&path).unwrap();
            assert_eq!(volume.drive, Drive::Fixed, "{volume:?}");
            assert_eq!(volume.read_only, Some(false), "{volume:?}");
            assert!(volume.file_system.is_some() && volume.free_bytes.is_some(), "{volume:?}");
        }
    }

    #[test]
    fn a_root_loses_only_the_prefix_of_a_canonical_path() {
        assert_eq!(without_verbatim(r"\\?\C:\Data\"), r"C:\Data\");
        assert_eq!(without_verbatim(r"\\?\UNC\server\share\"), r"\\server\share\");
        assert_eq!(without_verbatim(r"\\?\Volume{1}\"), r"\\?\Volume{1}\");
        assert_eq!(without_verbatim(r"D:\"), r"D:\");
    }
}
