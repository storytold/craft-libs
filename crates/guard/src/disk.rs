//! The free space of a disk.

use std::path::Path;

/// The bytes that this user can still write to the disk of the folder `path`. `None` when the system does
/// not say.
#[cfg(unix)]
pub fn free_space(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt as _;

    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut answer = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: the path ends with a zero byte, and the buffer has the type that the call fills.
    let failed = unsafe { libc::statvfs(path.as_ptr(), answer.as_mut_ptr()) } != 0;
    if failed {
        return None;
    }
    // SAFETY: the call succeeded and filled the buffer. All bits zero are valid too.
    let answer = unsafe { answer.assume_init() };
    // the number of blocks has 32 bits on a Mac
    #[cfg_attr(not(target_os = "macos"), expect(clippy::useless_conversion))]
    let blocks = u64::from(answer.f_bavail);
    blocks.checked_mul(answer.f_frsize)
}

#[cfg(windows)]
pub fn free_space(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    // SAFETY: the path ends with a zero, `free` lives during the call, and the other two may be null.
    let done = unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &raw mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (done != 0).then_some(free)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_has_a_disk() {
        assert!(free_space(Path::new(env!("CARGO_MANIFEST_DIR"))).is_some());
        assert_eq!(free_space(&Path::new(env!("CARGO_MANIFEST_DIR")).join("no/such/folder")), None);
    }
}
