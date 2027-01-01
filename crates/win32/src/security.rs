//! Files and folders created with a security descriptor of their own, and the owner and access list of an open one,
//! read and replaced in this process. `craft_owner_only` decides what a descriptor must say; this module
//! only passes it to Windows and gives back what Windows holds, as the bytes of a self-relative descriptor. The user
//! and integrity level this process runs as are read from its access token.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::{AsRawHandle as _, BorrowedHandle, FromRawHandle as _, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{ERROR_SUCCESS, GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree, WIN32_ERROR};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW, GetSecurityInfo, SDDL_REVISION_1,
    SE_FILE_OBJECT, SetNamedSecurityInfoW, SetSecurityInfo,
};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, GetSecurityDescriptorLength, GetSecurityDescriptorOwner, GetTokenInformation,
    OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_INFORMATION_CLASS,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TOKEN_USER, TokenIntegrityLevel, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CREATE_NEW, CreateDirectoryW, CreateFileW, DELETE, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL,
    FILE_ATTRIBUTE_SYSTEM, FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_RENAME_INFO, FILE_SHARE_DELETE,
    FILE_SHARE_MODE, FILE_SHARE_NONE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileDispositionInfo, FileDispositionInfoEx, FileIdInfo, FileRenameInfo,
    GetFileInformationByHandle, GetFileInformationByHandleEx, GetVolumeInformationByHandleW, MoveFileExW, READ_CONTROL, ReOpenFile,
    SetFileInformationByHandle, WRITE_DAC, WRITE_OWNER,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// `FILE_PERSISTENT_ACLS`: the flag of a volume that keeps and enforces access lists.
const FILE_PERSISTENT_ACLS: u32 = 0x8;

/// Memory Windows allocated with `LocalAlloc` for the caller to free. Dropping it frees it, once.
struct Local(*mut std::ffi::c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a block an API documented to use `LocalAlloc` returned (or null, which `LocalFree`
        // ignores). This value is its only owner, and nothing that borrows from it outlives it.
        unsafe { LocalFree(self.0) };
    }
}

/// A valid self-relative security descriptor.
pub struct SecurityDescriptor(Local);

impl SecurityDescriptor {
    /// The descriptor the SDDL text `sddl` stands for.
    pub fn from_sddl(sddl: &str) -> io::Result<Self> {
        let sddl = wide(sddl.encode_utf16())?;
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: `sddl` ends in a null and lives through the call, `descriptor` is a valid place for one pointer, and
        // the size is optional. On success the block written there is `LocalAlloc`ed and the caller's to free.
        let made = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut descriptor, null_mut()) };
        if made == 0 {
            return Err(io::Error::last_os_error());
        }
        Self::owning(descriptor)
    }

    /// The owner and access list of the file or folder `handle` is open on, which needs `READ_CONTROL`.
    pub fn of_file(handle: BorrowedHandle<'_>) -> io::Result<Self> {
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: `handle` is open for the whole call. The four pointers into the descriptor are optional and not
        // asked for, and `descriptor` is a valid place for one pointer. On success the block written there is
        // `LocalAlloc`ed, self-relative and the caller's to free.
        let status = unsafe {
            GetSecurityInfo(
                handle.as_raw_handle(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            )
        };
        succeeded(status)?;
        Self::owning(descriptor)
    }

    /// The owner and access list of the file or folder `path`, whose contents are not opened, so a file open for
    /// writing elsewhere can be asked about.
    pub fn of_path(path: &Path) -> io::Result<Self> {
        let path = wide_path(path)?;
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: `path` ends in a null and lives through the call. The four pointers into the descriptor are optional
        // and not asked for, and `descriptor` is a valid place for one pointer. On success the block written there is
        // `LocalAlloc`ed, self-relative and the caller's to free.
        let status = unsafe {
            GetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            )
        };
        succeeded(status)?;
        Self::owning(descriptor)
    }

    /// Takes over `descriptor`, a `LocalAlloc`ed descriptor a successful call returned.
    fn owning(descriptor: PSECURITY_DESCRIPTOR) -> io::Result<Self> {
        if descriptor.is_null() {
            return Err(io::Error::other("Windows returned no security descriptor"));
        }
        Ok(Self(Local(descriptor)))
    }

    /// A copy of the descriptor's bytes, in the self-relative layout.
    pub fn to_bytes(&self) -> Vec<u8> {
        // SAFETY: `self.0` holds a valid descriptor. In the self-relative layout, which both constructors give, the
        // header, owner and lists are one block of the length `GetSecurityDescriptorLength` returns, all initialized.
        // The slice is copied before `self` can be dropped.
        unsafe {
            let length = GetSecurityDescriptorLength(self.0.0) as usize;
            std::slice::from_raw_parts(self.0.0.cast::<u8>(), length).to_vec()
        }
    }

    /// The access list, which points into `self`. A descriptor with none, or with the null list that lets every
    /// account in, is an error, so neither is ever handed on as a list to set.
    fn access_list(&self) -> io::Result<*const ACL> {
        let (mut present, mut defaulted) = (0, 0);
        let mut list: *mut ACL = null_mut();
        // SAFETY: `self.0` holds a valid descriptor and the three out-pointers are valid places for their types.
        if unsafe { GetSecurityDescriptorDacl(self.0.0, &mut present, &mut list, &mut defaulted) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if present == 0 || list.is_null() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "the security descriptor has no access list"));
        }
        Ok(list)
    }

    /// The owner, which points into `self`. A descriptor with none is an error.
    fn owner(&self) -> io::Result<PSID> {
        let mut defaulted = 0;
        let mut owner: PSID = null_mut();
        // SAFETY: `self.0` holds a valid descriptor and both out-pointers are valid places for their types.
        if unsafe { GetSecurityDescriptorOwner(self.0.0, &mut owner, &mut defaulted) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if owner.is_null() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "the security descriptor has no owner"));
        }
        Ok(owner)
    }

    /// Security attributes that name this descriptor, for a handle that child processes don't inherit. They point
    /// into `self` and are used only while it is borrowed.
    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: self.0.0, bInheritHandle: 0 }
    }
}

/// The SID of the user this process runs as, in the form `S-1-5-21-…`.
pub fn current_user_sid() -> io::Result<String> {
    let user = process_token(TokenUser, size_of::<TOKEN_USER>())?;
    // SAFETY: Windows wrote a `TOKEN_USER` at the start of `user`, which is large enough and aligned for it. The SID it
    // points to is valid and in the same buffer, which outlives the call.
    unsafe { sid_text((*user.as_ptr().cast::<TOKEN_USER>()).User.Sid) }
}

/// The SID of the mandatory label this process runs at, in the form `S-1-16-…`, whose last number is its integrity
/// level.
pub fn current_integrity_sid() -> io::Result<String> {
    let label = process_token(TokenIntegrityLevel, size_of::<TOKEN_MANDATORY_LABEL>())?;
    // SAFETY: Windows wrote a `TOKEN_MANDATORY_LABEL` at the start of `label`, which is large enough and aligned for it.
    // The SID it points to is valid and in the same buffer, which outlives the call.
    unsafe { sid_text((*label.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid) }
}

/// What this process's access token says about `class`, whose structure takes at least `least` bytes. The structure is
/// at the start of the buffer, and what it points to follows it there. The buffer is of `u64`s, so it is aligned for a
/// structure that holds a pointer.
fn process_token(class: TOKEN_INFORMATION_CLASS, least: usize) -> io::Result<Vec<u64>> {
    let mut token = null_mut();
    // SAFETY: `GetCurrentProcess` returns a pseudo handle that needs no closing, and `token` is a valid place for one
    // handle.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call succeeded, so `token` is an open handle that only this value owns and closes.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut size = 0;
    // SAFETY: a null buffer of length 0 is how the size is asked for: nothing is written but `size`.
    unsafe { GetTokenInformation(token.as_raw_handle(), class, null_mut(), 0, &mut size) };
    if (size as usize) < least {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0u64; (size as usize).div_ceil(size_of::<u64>())];
    // SAFETY: `buffer` holds at least `size` writable bytes, and `token` is open for the call.
    if unsafe { GetTokenInformation(token.as_raw_handle(), class, buffer.as_mut_ptr().cast(), size, &mut size) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(buffer)
}

/// `sid` as text, `S-1-…`.
///
/// # Safety
///
/// `sid` points to a valid SID that lives through the call.
unsafe fn sid_text(sid: PSID) -> io::Result<String> {
    let mut text = null_mut();
    // SAFETY: the caller gives a valid SID that is still alive, and `text` is a valid place for one pointer.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let owned = Local(text.cast());
    // SAFETY: on success `text` is a null-terminated string that `owned` keeps alive until the copy is made, and every
    // offset read is at or before its terminator.
    let units: Vec<u16> = unsafe { (0..).map(|at| *text.add(at)).take_while(|&unit| unit != 0).collect() };
    drop(owned);
    String::from_utf16(&units).map_err(io::Error::other)
}

/// Creates the file `path` with `descriptor`, in the one call that creates it, and opens it for writing, for reading its
/// descriptor, and for [`rename_open_file`] and [`delete_open_file`]. No other handle can read, write, rename or delete
/// it until this one is closed. An existing `path` is an error of kind [`io::ErrorKind::AlreadyExists`].
pub fn create_file(path: &Path, descriptor: &SecurityDescriptor) -> io::Result<File> {
    create_file_sharing(path, descriptor, DELETE, FILE_SHARE_NONE, 0)
}

/// [`create_file`], but the file can be opened, renamed and deleted through other handles meanwhile, as one that
/// [`File::create_new`] opens can.
pub fn create_shared_file(path: &Path, descriptor: &SecurityDescriptor) -> io::Result<File> {
    create_shared_file_with_attributes(path, descriptor, 0)
}

/// [`create_shared_file`] with hidden (`0x2`), system (`0x4`), or both set at creation. Zero requests neither.
/// Any other bit returns [`io::ErrorKind::InvalidInput`].
pub fn create_shared_file_with_attributes(path: &Path, descriptor: &SecurityDescriptor, attributes: u32) -> io::Result<File> {
    const ALLOWED: u32 = FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM;
    if attributes & !ALLOWED != 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "unsupported file attributes"));
    }
    // Without DELETE access: with it, programs that don't share deletion could not open the file.
    create_file_sharing(path, descriptor, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, attributes)
}

/// Whether the volume that holds the open file or folder `handle` keeps an access list for each file, as NTFS does and
/// FAT32 and exFAT don't. Windows ignores the descriptor a file is created with on a volume that keeps none.
pub fn volume_keeps_access_lists(handle: BorrowedHandle<'_>) -> io::Result<bool> {
    let mut flags = 0;
    // SAFETY: `handle` is open for the whole call and `flags` is a valid place for one number. The names of the volume
    // and its file system, the serial number and the longest name are optional and not asked for.
    let told = unsafe { GetVolumeInformationByHandleW(handle.as_raw_handle(), null_mut(), 0, null_mut(), null_mut(), &mut flags, null_mut(), 0) };
    if told == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(flags & FILE_PERSISTENT_ACLS != 0)
}

/// Creates the file `path` with `descriptor` and opens it for writing and for reading its descriptor, with the access
/// rights `more` besides, what `share` lets other handles do, and the file attributes `with`.
fn create_file_sharing(path: &Path, descriptor: &SecurityDescriptor, more: u32, share: FILE_SHARE_MODE, with: u32) -> io::Result<File> {
    let path = wide_path(path)?;
    let attributes = descriptor.attributes();
    // `FILE_ATTRIBUTE_NORMAL` stands for no other attribute.
    let with = if with == 0 { FILE_ATTRIBUTE_NORMAL } else { with };
    // SAFETY: `path` ends in a null, and it, `attributes` and the descriptor it points to live through the call. The
    // template handle is optional.
    let handle = unsafe { CreateFileW(path.as_ptr(), GENERIC_WRITE | READ_CONTROL | more, share, &attributes, CREATE_NEW, with, null_mut()) };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call succeeded, so `handle` is an open file handle that only this value owns and closes.
    Ok(File::from(unsafe { OwnedHandle::from_raw_handle(handle) }))
}

/// Deletes the open `file`, whatever name it has now, so a file that took its earlier name stays. `file` must share
/// deletion, as one from [`create_shared_file`] does. On a volume without POSIX deletion the name goes once every handle
/// to the file is closed.
pub fn delete_shared_file(file: &File) -> io::Result<()> {
    // `file` itself has no DELETE access: while it did, programs that don't share deletion could not open the file.
    // SAFETY: `file` is open through the call.
    let handle = unsafe { ReOpenFile(file.as_raw_handle(), DELETE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, 0) };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call succeeded, so `handle` is an open file handle that only this value owns and closes.
    delete_open_file(&File::from(unsafe { OwnedHandle::from_raw_handle(handle) }))
}

/// Deletes the open `file`, whatever name it has now. `file` needs DELETE access, as one from [`create_file`] has. On a
/// volume without POSIX deletion the name goes once every handle to the file is closed.
pub fn delete_open_file(file: &File) -> io::Result<()> {
    let posix = FILE_DISPOSITION_INFO_EX { Flags: FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS };
    // SAFETY: `file` is open, and `posix` has the type of this class, the size given, and lives through the call.
    let deleted = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfoEx,
            (&raw const posix).cast(),
            size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        )
    };
    if deleted != 0 {
        return Ok(());
    }
    // FAT volumes and older Windows versions have only the plain deletion.
    let plain = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: as above, for `plain`.
    let deleted = unsafe {
        SetFileInformationByHandle(file.as_raw_handle(), FileDispositionInfo, (&raw const plain).cast(), size_of::<FILE_DISPOSITION_INFO>() as u32)
    };
    if deleted == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Gives the open `file` the name `to` on the same volume, whatever name it has now. `file` needs DELETE access, as one
/// from [`create_file`] has, and stays open. An existing `to` is not replaced: that is an error of kind
/// [`io::ErrorKind::AlreadyExists`].
pub fn rename_open_file(file: &File, to: &Path) -> io::Result<()> {
    let to = wide_path(to)?;
    // The structure ends in the name, whose length counts bytes and not the terminating null.
    let name_at = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let too_long = |_| io::Error::new(io::ErrorKind::InvalidInput, "the new name is too long");
    let name_bytes = u32::try_from((to.len() - 1) * size_of::<u16>()).map_err(too_long)?;
    let size = u32::try_from(name_at + to.len() * size_of::<u16>()).map_err(too_long)?;
    // Of `u64`s, so it is aligned for a structure that holds a handle. All zero: an existing file is not replaced, and
    // the name is not relative to an open folder.
    let mut info = vec![0u64; (size as usize).max(size_of::<FILE_RENAME_INFO>()).div_ceil(size_of::<u64>())];
    let start = info.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: `info` is aligned for the structure, and holds it and the name after it, which `size` counts. `file` is
    // open and `info` lives through the call.
    let renamed = unsafe {
        (&raw mut (*start).FileNameLength).write(name_bytes);
        to.as_ptr().copy_to_nonoverlapping((&raw mut (*start).FileName).cast::<u16>(), to.len());
        SetFileInformationByHandle(file.as_raw_handle(), FileRenameInfo, start.cast(), size)
    };
    if renamed == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Creates the folder `path` with `descriptor`, in the one call that creates it. An existing `path` is an error of
/// kind [`io::ErrorKind::AlreadyExists`], and a missing parent one of kind [`io::ErrorKind::NotFound`].
pub fn create_dir(path: &Path, descriptor: &SecurityDescriptor) -> io::Result<()> {
    let path = wide_path(path)?;
    let attributes = descriptor.attributes();
    // SAFETY: `path` ends in a null, and it, `attributes` and the descriptor it points to live through the call.
    if unsafe { CreateDirectoryW(path.as_ptr(), &attributes) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Renames the file `from` to `to` on the same volume. Unlike [`std::fs::rename`], it doesn't replace an existing
/// `to`: that is an error of kind [`io::ErrorKind::AlreadyExists`].
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    let from = wide_path(from)?;
    let to = wide_path(to)?;
    // SAFETY: both paths end in a null and live through the call.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Replaces the access list of the file `path` with `descriptor`'s, and stops the file from inheriting its folder's.
pub fn set_access_list(path: &Path, descriptor: &SecurityDescriptor) -> io::Result<()> {
    let path = wide_path(path)?;
    let list = descriptor.access_list()?;
    // SAFETY: `path` ends in a null and lives through the call, and `list` points into `descriptor`, which is borrowed
    // through it. The owner, group and audit list are not in the information asked to be set, so they may be null.
    succeeded(unsafe {
        SetNamedSecurityInfoW(
            path.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            list,
            null(),
        )
    })
}

/// Makes `descriptor`'s owner the owner of the file `path`.
pub fn set_owner(path: &Path, descriptor: &SecurityDescriptor) -> io::Result<()> {
    let path = wide_path(path)?;
    let owner = descriptor.owner()?;
    // SAFETY: `path` ends in a null and lives through the call, and `owner` points into `descriptor`, which is
    // borrowed through it. The group and both lists are not in the information asked to be set, so they may be null.
    succeeded(unsafe { SetNamedSecurityInfoW(path.as_ptr(), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION, owner, null_mut(), null(), null()) })
}

/// Another handle to the file or folder that is open as `file` and has the name `path`, with the access rights `access`.
/// A link at `path` is opened itself. When `path` leads to something else by now, that is an error. `ReOpenFile` needs no name, but it refuses every folder.
fn open_again(file: &File, path: &Path, access: u32) -> io::Result<File> {
    let again = OpenOptions::new().access_mode(access).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).open(path)?;
    // `file` is still open, so no other file can have its number.
    if file_id(&again)? == file_id(file)? { Ok(again) } else { Err(io::Error::other("another file has the name now")) }
}

/// An error when `path` does not lead to the file or folder that is open as `file` by now. A link at `path` is not
/// followed. Another program that has the file open does not keep this from being answered.
pub fn check_name_of(file: &File, path: &Path) -> io::Result<()> {
    open_again(file, path, FILE_READ_ATTRIBUTES).map(drop)
}

/// What tells the open file or folder `file` from every other one: its volume's serial number and its number there. The
/// number has 128 bits, since ReFS files can share the 64-bit one. A volume that has no 128-bit numbers gives the other.
fn file_id(file: &File) -> io::Result<(u64, u128)> {
    let mut full = FILE_ID_INFO::default();
    // SAFETY: `file` is open, and `full` has the type of this class, the size given, and lives through the call.
    let told = unsafe { GetFileInformationByHandleEx(file.as_raw_handle(), FileIdInfo, (&raw mut full).cast(), size_of::<FILE_ID_INFO>() as u32) };
    if told != 0 {
        return Ok((full.VolumeSerialNumber, u128::from_le_bytes(full.FileId.Identifier)));
    }
    let mut about = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `file` is open through the call, and `about` is a valid place for the structure.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut about) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((about.dwVolumeSerialNumber.into(), u128::from(about.nFileIndexHigh) << 32 | u128::from(about.nFileIndexLow)))
}

/// Makes `descriptor`'s access list and then its owner those of the file or folder that is open as `file` and has the
/// name `path`, and stops it from inheriting its folder's entries. What a folder holds inherits the new list. Only the
/// file open as `file` is changed: when `path` leads to another one by now, the call fails. When only the owner can't be
/// set, the call fails too, and the file keeps the new list. The user must be allowed to change the list, as the owner
/// of a file is, and the new list must let the user set the owner.
pub fn set_access_list_and_owner_of(file: &File, path: &Path, descriptor: &SecurityDescriptor) -> io::Result<()> {
    let (list, owner) = (descriptor.access_list()?, descriptor.owner()?);
    // `SetSecurityInfo` reads the folder's own descriptor before it changes what is in it.
    let listed = open_again(file, path, READ_CONTROL | WRITE_DAC)?;
    let information = DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION;
    // SAFETY: `listed` is open through the call, and `list` points into `descriptor`, which is borrowed through it. The
    // owner, group and audit list are not in the information asked to be set, so they may be null.
    succeeded(unsafe { SetSecurityInfo(listed.as_raw_handle(), SE_FILE_OBJECT, information, null_mut(), null_mut(), list, null()) })?;
    // Opened only now: the earlier list can refuse the right to set the owner.
    let owned = open_again(file, path, WRITE_OWNER)?;
    // SAFETY: `owned` is open through the call, and `owner` points into `descriptor`, which is borrowed through it. The
    // group and both lists are not in the information asked to be set, so they may be null.
    succeeded(unsafe { SetSecurityInfo(owned.as_raw_handle(), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION, owner, null_mut(), null(), null()) })
}

/// The error a security function returned as its result.
fn succeeded(status: WIN32_ERROR) -> io::Result<()> {
    if status == ERROR_SUCCESS { Ok(()) } else { Err(io::Error::from_raw_os_error(status as i32)) }
}

/// `text` with the null Windows ends a string at. Text with a null inside is an error: Windows would use the part
/// before it.
fn wide(text: impl Iterator<Item = u16>) -> io::Result<Vec<u16>> {
    let mut wide: Vec<u16> = text.collect();
    if wide.contains(&0) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "the text has a null character in it"));
    }
    wide.push(0);
    Ok(wide)
}

/// The path length, in UTF-16 units, from which `CreateDirectoryW` refuses a path without the `\\?\` prefix. The other
/// functions here refuse one from 260.
const LONG_PATH: usize = 248;

/// `path` for a Windows function. If either form reaches [`LONG_PATH`], use the absolute form.
/// Add the `\\?\` prefix if the absolute form needs it.
pub(crate) fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    let given = wide(path.as_os_str().encode_wide())?;
    let absolute: Vec<u16> = std::path::absolute(path)?.as_os_str().encode_wide().collect();
    if absolute.len() < LONG_PATH {
        let given_len = given.len() - 1; // Exclude the terminating null.
        return if given_len >= LONG_PATH { wide(absolute.into_iter()) } else { Ok(given) };
    }
    let starts = |prefix: &str| absolute.iter().copied().take(prefix.len()).eq(prefix.encode_utf16());
    // Already without the limit, or a device.
    let prefix = if starts(r"\\?\") || starts(r"\\.\") {
        return Ok(given);
    } else if starts(r"\\") {
        r"\\?\UNC\"
    } else {
        r"\\?\"
    };
    // A share's own two backslashes are part of the prefix.
    let rest = if starts(r"\\") { 2 } else { 0 };
    wide(prefix.encode_utf16().chain(absolute.into_iter().skip(rest)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A long path uses its absolute form, with a verbatim prefix only when needed.
    #[test]
    fn a_long_path_is_passed_without_the_length_limit() {
        let passed = |path: &str| {
            let mut units = wide_path(Path::new(path)).unwrap();
            assert_eq!(units.pop(), Some(0));
            String::from_utf16(&units).unwrap()
        };
        let long = "x".repeat(100);
        assert_eq!(passed(r"C:\a/b"), r"C:\a/b");
        let padding = "x".repeat(LONG_PATH - r"C:\".len() - r"\..\a".len());
        assert_eq!(passed(&format!(r"C:\{padding}\..\a")), r"C:\a");
        assert_eq!(passed(&format!(r"C:\{long}/{long}\..\{long}\{long}")), format!(r"\\?\C:\{long}\{long}\{long}"));
        assert_eq!(passed(&format!(r"\\host\share\{long}\{long}\{long}")), format!(r"\\?\UNC\host\share\{long}\{long}\{long}"));
        let verbatim = format!(r"\\?\C:\{long}\{long}\{long}");
        assert_eq!(passed(&verbatim), verbatim);
        assert_eq!(wide_path(Path::new("a\0b")).unwrap_err().kind(), io::ErrorKind::InvalidInput);
    }
}
