//! Handle-relative file operations for confined access.

use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::path::PathBuf;
use std::ptr::{null, null_mut};

use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE, OBJ_CASE_INSENSITIVE, RtlNtStatusToDosError, UNICODE_STRING,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_EXECUTE,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FILE_TYPE_DISK, GetDriveTypeW, GetFileInformationByHandle, GetFileType, GetFinalPathNameByHandleW, GetVolumeInformationByHandleW, SYNCHRONIZE,
    VOLUME_NAME_DOS,
};
use windows_sys::Win32::System::IO::{DeviceIoControl, GetOverlappedResult, IO_STATUS_BLOCK, OVERLAPPED};
use windows_sys::Win32::System::Ioctl::FSCTL_GET_REPARSE_POINT;
use windows_sys::Win32::System::SystemServices::{FILE_SUPPORTS_HARD_LINKS, IO_REPARSE_TAG_MOUNT_POINT, IO_REPARSE_TAG_SYMLINK};
use windows_sys::Win32::System::Threading::CreateEventW;
use windows_sys::Win32::System::WindowsProgramming::{DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOTE, DRIVE_REMOVABLE};

/// Opens a local DOS drive's root. Errors if the drive is remote, missing, or not an NTFS volume with hard links.
pub fn open_drive(drive: u8) -> io::Result<File> {
    if !drive.is_ascii_alphabetic() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let root = [u16::from(drive), u16::from(b':'), u16::from(b'\\'), 0];
    // SAFETY: root is a nul-terminated DOS drive root and lives through the call.
    let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
    if kind == DRIVE_REMOTE {
        return Err(io::ErrorKind::NetworkUnreachable.into());
    }
    if !matches!(kind, DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_CDROM | DRIVE_RAMDISK) {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let path = OsString::from_wide(&root[..3]);
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | FILE_EXECUTE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let mut flags = 0;
    let mut filesystem = [0u16; 32];
    let units = filesystem.len() as u32;
    // SAFETY: file stays open, flags is a writable u32, and filesystem is a writable buffer of `units` code units.
    let status = unsafe {
        GetVolumeInformationByHandleW(file.as_raw_handle(), null_mut(), 0, null_mut(), null_mut(), &mut flags, filesystem.as_mut_ptr(), units)
    };
    if status == 0 {
        return Err(io::Error::last_os_error());
    }
    if flags & FILE_SUPPORTS_HARD_LINKS == 0 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    // Only NTFS gives every file a 64-bit index that is unique on its volume, and the identity checks rely on it.
    // ReFS also supports hard links but does not guarantee that uniqueness, so any other filesystem is refused.
    let end = filesystem.iter().position(|&unit| unit == 0).unwrap_or(filesystem.len());
    if String::from_utf16_lossy(&filesystem[..end]) != "NTFS" {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok(file)
}

/// Access to one child of an already open directory.
#[derive(Clone, Copy)]
pub enum ChildAccess {
    /// Open the entry itself for attributes, including a reparse point.
    Inspect,
    /// Hold an existing directory so it cannot be renamed while in use.
    Directory,
    /// Open an existing file for reading.
    Read,
    /// Open an existing file for writing without truncating it.
    Write,
    /// Create a new regular file and open it for writing.
    Create,
}

/// Opens one literal child of `directory`, without following a reparse point or sharing deletion.
pub fn open_child(directory: &File, name: &OsStr, access: ChildAccess) -> io::Result<File> {
    let mut name: Vec<u16> = name.encode_wide().collect();
    if name.is_empty()
        || name == [u16::from(b'.')]
        || name == [u16::from(b'.'), u16::from(b'.')]
        || name.iter().any(|code| matches!(code, 0 | 47 | 58 | 92))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let length = u16::try_from(name.len().saturating_mul(2)).map_err(io::Error::other)?;
    let mut name = UNICODE_STRING { Length: length, MaximumLength: length, Buffer: name.as_mut_ptr() };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: directory.as_raw_handle(),
        ObjectName: &mut name,
        Attributes: OBJ_CASE_INSENSITIVE,
        SecurityDescriptor: null_mut(),
        SecurityQualityOfService: null_mut(),
    };
    let desired = match access {
        ChildAccess::Inspect => FILE_READ_ATTRIBUTES,
        ChildAccess::Directory => FILE_READ_ATTRIBUTES | FILE_EXECUTE,
        ChildAccess::Read => GENERIC_READ,
        ChildAccess::Write | ChildAccess::Create => GENERIC_WRITE | FILE_READ_ATTRIBUTES,
    };
    let (disposition, options) = match access {
        ChildAccess::Create => (FILE_CREATE, FILE_NON_DIRECTORY_FILE),
        ChildAccess::Directory => (FILE_OPEN, FILE_DIRECTORY_FILE),
        _ => (FILE_OPEN, 0),
    };
    let mut handle = null_mut();
    let mut status_block = IO_STATUS_BLOCK::default();
    // SAFETY: directory stays open, attributes points to the live counted UTF-16 name, handle and status_block
    // are writable outputs, and there is no allocation size, extended attribute list or security descriptor.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            desired | SYNCHRONIZE,
            &attributes,
            &mut status_block,
            null(),
            FILE_ATTRIBUTE_NORMAL,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            disposition,
            options | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            null(),
            0,
        )
    };
    if status < 0 {
        // SAFETY: the input is the status value returned by NtCreateFile.
        return Err(io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32));
    }
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::other("Windows returned no file handle"));
    }
    // SAFETY: success transfers ownership of the new handle to the caller. File closes it once.
    Ok(File::from(unsafe { OwnedHandle::from_raw_handle(handle) }))
}

/// Returns the normalized DOS path reported for the held handle.
pub fn final_path(file: &File) -> io::Result<PathBuf> {
    let mut buffer = vec![0; 260];
    loop {
        let capacity = u32::try_from(buffer.len()).map_err(io::Error::other)?;
        // SAFETY: file remains open and buffer contains capacity writable UTF-16 slots.
        let length =
            unsafe { GetFinalPathNameByHandleW(file.as_raw_handle(), buffer.as_mut_ptr(), capacity, VOLUME_NAME_DOS | FILE_NAME_NORMALIZED) };
        if length == 0 {
            return Err(io::Error::last_os_error());
        }
        if length < capacity {
            buffer.truncate(length as usize);
            return Ok(OsString::from_wide(&buffer).into());
        }
        buffer.resize(length as usize + 1, 0);
    }
}

/// Whether an open disk entry is a directory or a reparse point, and how many names it has.
#[derive(Clone, Copy)]
pub struct EntryInfo {
    /// The entry is a directory.
    pub directory: bool,
    /// The entry is a reparse point opened without following it.
    pub reparse: bool,
    /// The serial number of the volume holding the entry.
    pub volume: u32,
    /// The file index as reported by this API.
    pub file_index: u64,
    /// The number of links reported by the volume.
    pub links: u32,
}

/// Reads attributes and link count from the held handle. Rejects nondisk handles.
pub fn entry_info(file: &File) -> io::Result<EntryInfo> {
    // SAFETY: file remains open and the call takes no output pointers.
    if unsafe { GetFileType(file.as_raw_handle()) } != FILE_TYPE_DISK {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file remains open and info is valid for one BY_HANDLE_FILE_INFORMATION.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(EntryInfo {
        directory: info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0,
        reparse: info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0,
        volume: info.dwVolumeSerialNumber,
        file_index: u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow),
        links: info.nNumberOfLinks,
    })
}

/// Reads the target of a symbolic link or junction directly from a held reparse-point handle. The
/// request is overlapped with its own event, so a handle opened for overlapped I/O is waited on
/// before the buffer is read; a synchronous handle completes in the call.
pub fn link_target(file: &File) -> io::Result<PathBuf> {
    // Windows defines MAXIMUM_REPARSE_DATA_BUFFER_SIZE as 16 KiB.
    let mut buffer = vec![0; 16 * 1024];
    // SAFETY: a manual-reset event with no attributes and no name, or null on failure.
    let event = unsafe { CreateEventW(null(), 1, 0, null()) };
    if event.is_null() {
        return Err(io::Error::last_os_error());
    }
    // The low-order bit of hEvent asks that no completion packet be queued to a completion port the handle
    // may be associated with; the event itself is still used for the wait.
    let mut overlapped = OVERLAPPED { hEvent: (event as usize | 1) as windows_sys::Win32::Foundation::HANDLE, ..OVERLAPPED::default() };
    let mut bytes = 0;
    // SAFETY: file stays open, buffer has 16 KiB of writable storage, bytes and overlapped live until the
    // request is waited on below, and the request has no input.
    let told = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_GET_REPARSE_POINT,
            null(),
            0,
            buffer.as_mut_ptr().cast(),
            buffer.len() as u32,
            &mut bytes,
            &mut overlapped,
        )
    };
    let done = if told != 0 {
        Ok(())
    } else {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_IO_PENDING as i32) {
            // SAFETY: file and overlapped are live, and the wait returns only once the request has finished.
            if unsafe { GetOverlappedResult(file.as_raw_handle(), &overlapped, &mut bytes, 1) } != 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        } else {
            Err(error)
        }
    };
    // SAFETY: event came from CreateEventW above and is closed exactly once.
    unsafe { CloseHandle(event) };
    done?;
    buffer.truncate(bytes as usize);
    reparse_target(&buffer)
}

/// Extracts the substitute name used by the filesystem for a symlink or junction.
fn reparse_target(bytes: &[u8]) -> io::Result<PathBuf> {
    let [t0, t1, t2, t3, d0, d1, _, _, o0, o1, l0, l1, ..] = bytes else {
        return Err(io::ErrorKind::InvalidData.into());
    };
    let tag = u32::from_le_bytes([*t0, *t1, *t2, *t3]);
    let payload = 8 + usize::from(u16::from_le_bytes([*d0, *d1]));
    let offset = usize::from(u16::from_le_bytes([*o0, *o1]));
    let length = usize::from(u16::from_le_bytes([*l0, *l1]));
    let base = match tag {
        IO_REPARSE_TAG_MOUNT_POINT => 16,
        IO_REPARSE_TAG_SYMLINK => 20,
        _ => return Err(io::ErrorKind::Unsupported.into()),
    };
    if length == 0 || length % 2 != 0 || offset % 2 != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let range = base + offset..base + offset + length;
    let raw = bytes.get(..payload).and_then(|payload| payload.get(range)).ok_or(io::ErrorKind::InvalidData)?;
    let mut target: Vec<u16> = raw.as_chunks::<2>().0.iter().copied().map(u16::from_le_bytes).collect();
    if target.contains(&0) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // A local substitute name uses the NT DOS-device prefix. Express just that case in
    // Win32's verbatim DOS-drive form, preserving the remaining characters exactly.
    if matches!(target.as_slice(), [92, 63, 63, 92, drive, 58, 92, ..] if u8::try_from(*drive).is_ok_and(|c| c.is_ascii_alphabetic())) {
        target[1] = u16::from(b'\\');
    }
    Ok(OsString::from_wide(&target).into())
}
