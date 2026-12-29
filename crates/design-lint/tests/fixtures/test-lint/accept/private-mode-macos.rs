//! Files and folders without an access control list on macOS, and code that macOS does not compile.

use craft_owner_only::{remove_access_list_opened_at as drop_list, replace_if_listed};
use craft_platform::owner_only;

fn each_system_has_its_own(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    return owner_only::open_new_private_file(path);
    #[cfg(target_os = "macos")]
    return craft_owner_only::open_new_file_without_list(path);
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let mut options = OpenOptions::new();
        #[cfg(unix)]
        options.mode(0o600);
        options.open(path)
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn sibling(dir: &Path) -> io::Result<()> {
    owner_only::create_private_dir_where_kept(dir)
}

#[cfg(all(unix, not(target_vendor = "apple")))]
fn sibling(dir: &Path) -> io::Result<()> {
    DirBuilder::new().mode(0o700).create(dir)
}

#[cfg(target_os = "linux")]
fn for_linux_alone(path: &Path) -> io::Result<File> {
    OpenOptions::new().mode(0o600).open(path)
}

#[cfg(unix)]
fn replaced_when_it_has_a_list(dir: BorrowedFd<'_>, path: &Path) -> io::Result<File> {
    let file = OpenOptions::new().mode(0o600).open(path)?;
    #[cfg(target_os = "macos")]
    let file = replace_if_listed(dir, path, file)?;
    Ok(file)
}

#[cfg(unix)]
fn through_a_function_of_the_file(dir: &Path) -> io::Result<()> {
    DirBuilder::new().mode(0o700).create(dir)?;
    #[cfg(target_os = "macos")]
    without_list(dir)?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn without_list(path: &Path) -> io::Result<()> {
    owner_only::remove_access_list(path)
}

#[cfg(unix)]
fn removes_the_list_it_read(path: &Path) -> io::Result<File> {
    let file = File::open(path)?;
    if file.metadata()?.mode() & 0o077 != 0 {
        return Err(refused());
    }
    #[cfg(target_os = "macos")]
    drop_list(path, &file)?;
    Ok(file)
}

#[cfg(unix)]
fn asks_for_the_list(path: &Path) -> io::Result<bool> {
    #[cfg(target_os = "macos")]
    if owner_only::has_access_list(path)? {
        return Ok(false);
    }
    Ok(fs::symlink_metadata(path)?.mode() & 0o077 == 0)
}

#[cfg(unix)]
fn is_open_to_others(meta: &Metadata) -> bool {
    meta.mode() & 0o077 != 0
}

#[cfg(unix)]
fn its_caller_removes_the_list(path: &Path) -> io::Result<File> {
    let file = open_private(path)?;
    #[cfg(target_os = "macos")]
    without_list(path)?;
    Ok(file)
}

#[cfg(unix)]
fn open_private(path: &Path) -> io::Result<File> {
    let file = File::open(path)?;
    if is_open_to_others(&file.metadata()?) { Err(refused()) } else { Ok(file) }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn trusts_the_mode_elsewhere(meta: &Metadata) -> bool {
    meta.mode() & 0o077 == 0
}

#[cfg(unix)]
fn other_reads_of_a_mode(meta: &Metadata, mode: u32) -> io::Result<u32> {
    if meta.mode() & 0o022 != 0 || mode & 0o077 != 0 {
        return Err(refused());
    }
    Ok(meta.mode() & 0o077)
}

#[cfg(unix)]
fn opens_without_a_list_on_macos(path: &Path) -> io::Result<File> {
    #[cfg(target_os = "macos")]
    return owner_only::open_new_file_without_list(path);
    #[cfg(unix)]
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

#[cfg(unix)]
fn makes_a_folder_without_a_list_on_macos(path: &Path) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    return owner_only::create_private_dir_where_kept(path);
    #[cfg(unix)]
    DirBuilder::new().mode(0o700).create(path)
}

fn only_the_unknown_vendor(path: &Path) -> io::Result<()> {
    #[cfg(target_vendor = "unknown")]
    DirBuilder::new().mode(0o700).create(path)?;
    Ok(())
}

#[cfg(unix)]
fn compares_an_unrelated_mode(options: &Options) -> bool {
    Options::mode(options) & 0o077 == 0
}
