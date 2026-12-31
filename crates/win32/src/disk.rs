//! The free space of a disk (`GetDiskFreeSpaceExW`), for a path of any characters.

use std::io;
use std::path::Path;
use std::ptr::null_mut;

use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

use crate::security::wide_path;

/// The bytes that this user can still write to the disk of the folder `path`.
pub fn free_space(path: &Path) -> io::Result<u64> {
    let path = share_with_end(wide_path(path)?);
    let mut free = 0u64;
    // SAFETY: `path` ends with a null, both it and `free` live until the call returns, and the other two results are
    // optional.
    let done = unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &raw mut free, null_mut(), null_mut()) };
    if done == 0 { Err(io::Error::last_os_error()) } else { Ok(free) }
}

/// `path`, which ends with a null, with a backslash at its end when it starts with two: `GetDiskFreeSpaceExW` needs one
/// after the name of a share (<https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-getdiskfreespaceexw>).
fn share_with_end(mut path: Vec<u16>) -> Vec<u16> {
    let [slash, backslash] = b"/\\".map(u16::from);
    let is_share = path.len() > 2 && path.iter().take(2).all(|unit| [slash, backslash].contains(unit));
    let end = path.len().saturating_sub(1);
    if is_share && path.get(end.saturating_sub(1)) != Some(&backslash) {
        path.insert(end, backslash);
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt as _;

    #[test]
    fn a_folder_whose_name_is_no_unicode_has_a_disk() {
        let mut name: Vec<u16> = format!("craft-win32-disk-{}-", std::process::id()).encode_utf16().collect();
        // half of a surrogate pair
        name.push(0xD800);
        let folder = std::env::temp_dir().join(OsString::from_wide(&name));
        std::fs::create_dir(&folder).unwrap();
        let free = free_space(&folder);
        let missing = free_space(&folder.join("missing"));
        std::fs::remove_dir(&folder).unwrap();
        assert!(free.is_ok(), "{free:?}");
        assert!(missing.is_err());
    }

    #[test]
    fn a_share_is_passed_with_a_backslash_at_its_end() {
        let passed = |path: &str| {
            let mut units = share_with_end(wide_path(Path::new(path)).unwrap());
            assert_eq!(units.pop(), Some(0));
            String::from_utf16(&units).unwrap()
        };
        let long = "x".repeat(250);
        assert_eq!(passed(r"\\host\share"), r"\\host\share\");
        assert_eq!(passed(r"\\host\share\"), r"\\host\share\");
        assert_eq!(passed("//host/share"), r"//host/share\");
        assert_eq!(passed(&format!(r"\\host\share\{long}")), format!(r"\\?\UNC\host\share\{long}\"));
        assert_eq!(passed(r"C:\folder"), r"C:\folder");
        assert_eq!(passed("folder"), "folder");
    }
}
