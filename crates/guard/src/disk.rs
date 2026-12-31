//! The free space of a disk.

use std::path::Path;

/// The bytes that this user can still write to the disk of the folder `path`. `None` when the system does
/// not say.
pub fn free_space(path: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        let disk = rustix::fs::statvfs(path).ok()?;
        disk.f_bavail.checked_mul(disk.f_frsize)
    }
    #[cfg(windows)]
    {
        craft_win32::disk::free_space(path).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_has_a_disk() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(free_space(here).is_some());
        assert_eq!(free_space(&here.join("no/such/folder")), None);
    }
}
