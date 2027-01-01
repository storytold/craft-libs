//! A folder held for name lookups must not be renamed while the handle is open, because the held
//! handle has to block a rename that would move an ancestor under the walk.

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::AsRawHandle as _;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use craft_win32::confine::{ChildAccess, final_path, open_child};
use windows_sys::Win32::Foundation::{GENERIC_WRITE, HANDLE};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_EXECUTE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_WRITE_ATTRIBUTES,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::FSCTL_SET_REPARSE_POINT;

/// Removes a scratch tree when dropped, so a failed assertion cannot leave it behind. A junction under `root/sub`
/// is removed without being followed, before the rest of the tree.
struct Scratch(PathBuf);

impl Drop for Scratch {
    /// Removes the junction without following it, then the scratch tree.
    fn drop(&mut self) {
        let _ = fs::remove_dir(self.0.join("root").join("sub"));
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A folder opened with `ChildAccess::Directory` can't be renamed until the handle is released.
#[test]
fn a_held_directory_cannot_be_renamed_while_open() {
    let base = std::env::temp_dir().join(format!("craft-win32-held-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    // Declared before the handles, so it is dropped after them.
    let _scratch = Scratch(base.clone());
    fs::create_dir_all(base.join("held")).expect("folder");
    // A folder opens with backup semantics; the parent is held with the same rights the walk uses.
    let parent = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | FILE_EXECUTE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(&base)
        .expect("parent handle");

    let held = open_child(&parent, OsStr::new("held"), ChildAccess::Directory).expect("held directory");
    let moved: PathBuf = base.join("moved");
    assert!(fs::rename(base.join("held"), &moved).is_err(), "a held directory was renamed");

    drop(held);
    fs::rename(base.join("held"), &moved).expect("rename after the handle is released");
    drop(parent);
}

/// What one probe run observed, printed so the CI log records where the file landed.
#[derive(Debug)]
struct Probe {
    set: String,
    create: String,
    final_path: String,
    leaf_outside: bool,
    leaf_inside: bool,
}

impl Probe {
    /// One line that names every field, so the CI log shows where the file landed.
    fn describe(&self) -> String {
        format!(
            "{}; {}; final path {}; leaf outside root: {}; leaf inside held folder: {}",
            self.set, self.create, self.final_path, self.leaf_outside, self.leaf_inside
        )
    }
}

/// Sets a mount-point (junction) reparse point on `folder`, pointing at `target`, through a new
/// handle that holds `access`. The reparse buffer is the documented `REPARSE_DATA_BUFFER` layout.
#[allow(unsafe_code)]
fn set_junction(folder: &Path, target: &Path, access: u32) -> io::Result<()> {
    let handle = OpenOptions::new().access_mode(access).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).open(folder)?;
    let print: Vec<u16> = target.as_os_str().encode_wide().collect();
    let mut substitute: Vec<u16> = r"\??\".encode_utf16().collect();
    substitute.extend(&print);
    // The path buffer holds the substitute name and the print name, each with a terminating NUL.
    let mut path_buffer = substitute.clone();
    path_buffer.push(0);
    path_buffer.extend(&print);
    path_buffer.push(0);

    let data_length = 8 + path_buffer.len() * 2;
    let mut buffer: Vec<u8> = Vec::with_capacity(8 + data_length);
    buffer.extend(IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
    buffer.extend((data_length as u16).to_le_bytes());
    buffer.extend(0u16.to_le_bytes());
    buffer.extend(0u16.to_le_bytes()); // SubstituteNameOffset
    buffer.extend(((substitute.len() * 2) as u16).to_le_bytes()); // SubstituteNameLength
    buffer.extend((((substitute.len() + 1) * 2) as u16).to_le_bytes()); // PrintNameOffset
    buffer.extend(((print.len() * 2) as u16).to_le_bytes()); // PrintNameLength
    for unit in &path_buffer {
        buffer.extend(unit.to_le_bytes());
    }

    let mut returned = 0u32;
    // SAFETY: the handle is open, buffer is a live reparse buffer of the length passed, and there is no output buffer.
    let ok = unsafe {
        DeviceIoControl(
            handle.as_raw_handle() as HANDLE,
            FSCTL_SET_REPARSE_POINT,
            buffer.as_ptr().cast(),
            buffer.len() as u32,
            null_mut(),
            0,
            &mut returned,
            null_mut(),
        )
    };
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// `IO_REPARSE_TAG_MOUNT_POINT`, from winnt.h.
const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;

/// Holds `root/sub` as the confined walk does, optionally sets a junction on it from another handle
/// with `access`, then creates `leaf.txt` through the held handle and records where it landed.
fn probe(label: &str, access: Option<u32>) -> Probe {
    let base = std::env::temp_dir().join(format!("craft-win32-junction-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    // Declared before the handles, so it is dropped after them.
    let _scratch = Scratch(base.clone());
    let root = base.join("root");
    let outside = base.join("outside");
    fs::create_dir_all(root.join("sub")).expect("held folder");
    fs::create_dir_all(&outside).expect("outside folder");
    let parent = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | FILE_EXECUTE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(&root)
        .expect("parent handle");
    let held = open_child(&parent, OsStr::new("sub"), ChildAccess::Directory).expect("held directory");

    let set = match access {
        None => "no junction (control)".to_owned(),
        Some(access) => match set_junction(&root.join("sub"), &outside, access) {
            Ok(()) => "set: ok".to_owned(),
            Err(error) => format!("set: refused: {error}"),
        },
    };
    let created = open_child(&held, OsStr::new("leaf.txt"), ChildAccess::Create);
    let (create, final_path_text) = match &created {
        Ok(file) => {
            ("create: ok".to_owned(), final_path(file).map_or_else(|error| format!("final path error: {error}"), |path| path.display().to_string()))
        }
        Err(error) => (format!("create: refused: {error}"), "none".to_owned()),
    };
    let outcome = Probe {
        set,
        create,
        final_path: final_path_text,
        leaf_outside: outside.join("leaf.txt").exists(),
        leaf_inside: root.join("sub").join("leaf.txt").exists(),
    };

    drop(created);
    drop(held);
    drop(parent);
    outcome
}

/// Can a junction set on a held directory send a new file outside the root? Records each case and
/// fails if a file lands outside. The control creates inside the held folder, which proves the probe.
#[test]
fn a_junction_set_on_a_held_directory_cannot_send_a_new_file_outside_the_root() {
    let control = probe("control", None);
    let attributes = probe("attributes", Some(FILE_WRITE_ATTRIBUTES));
    let generic = probe("generic", Some(GENERIC_WRITE));
    eprintln!("PROBE control: {}", control.describe());
    eprintln!("PROBE attributes: {}", attributes.describe());
    eprintln!("PROBE generic: {}", generic.describe());

    assert!(control.leaf_inside && !control.leaf_outside, "the control must create inside the held folder: {}", control.describe());
    for case in [&attributes, &generic] {
        assert!(!case.leaf_outside, "a new file escaped the root through a junction: {}", case.describe());
    }
}
