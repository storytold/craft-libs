//! Files and folders that keep the access control list of their folder on macOS.

use craft_owner_only as owner_only;

fn private_on_windows_alone(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    return owner_only::open_new_private_file(path);
    #[cfg(unix)]
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

fn a_folder(dir: &Path) -> io::Result<()> {
    #[cfg(windows)]
    owner_only::create_private_dir_where_kept(dir)?;
    #[cfg(not(windows))]
    DirBuilder::new().mode(0o700).create(dir)?;
    Ok(())
}

fn linux_has_the_other_code(path: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    owner_only::open_new_file_without_list(path)?;
    #[cfg(target_os = "macos")]
    OpenOptions::new().mode(0o600).open(path)?;
    #[cfg(windows)]
    owner_only::create_private_file_for_current_user(path, b"")?;
    Ok(())
}

#[cfg(all(unix, not(target_os = "linux")))]
fn windows_has_none(path: &Path) -> io::Result<File> {
    OpenOptions::new().mode(0o600).open(path)
}

#[cfg(target_vendor = "apple")]
fn a_folder_is_no_file(path: &Path) -> io::Result<File> {
    owner_only::create_private_dir_where_kept(path)?;
    OpenOptions::new().mode(0o600).open(path)
}

fn only_reads_the_list(path: &Path) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        OpenOptions::new().mode(0o600).open(path)?;
        owner_only::has_access_list(path)?;
    }
    #[cfg(windows)]
    owner_only::restrict_to_owner_where_kept(path)?;
    Ok(())
}

fn trusts_the_mode(path: &Path) -> io::Result<Vec<u8>> {
    #[cfg(unix)]
    if fs::metadata(path)?.mode() & 0o077 != 0 {
        return Err(refused());
    }
    fs::read(path)
}

#[cfg(unix)]
fn trusts_the_mode_of_the_permissions(meta: &Metadata) -> bool {
    0 == (OTHERS & PermissionsExt::mode(&meta.permissions()))
}

const OTHERS: u32 = 0o077;

/// The caller makes a new file without a list, which says nothing of the one it reads.
#[cfg(unix)]
fn is_private(meta: &Metadata) -> bool {
    meta.permissions().mode() & 0o077 == 0
}

#[cfg(unix)]
fn reads_or_makes(path: &Path) -> io::Result<File> {
    if is_private(&fs::metadata(path)?) {
        return File::open(path);
    }
    #[cfg(target_os = "macos")]
    return owner_only::open_new_file_without_list(path);
    #[cfg(not(target_os = "macos"))]
    File::create_new(path)
}

#[cfg(unix)]
fn checks_the_list_on_linux(path: &Path, file: &File) -> io::Result<bool> {
    #[cfg(target_os = "linux")]
    owner_only::remove_access_list_opened_at(path, file)?;
    Ok(file.metadata()?.mode() & 0o077 == 0)
}

#[cfg(target_os = "macos")]
fn another_comparison(meta: &Metadata) -> bool {
    (meta.mode() as u32 & 0o077) <= 0
}

#[cfg(target_os = "macos")]
fn one_caller_leaves_the_list(meta: &Metadata) -> bool {
    meta.mode() & 0o077 != 0
}

#[cfg(target_os = "macos")]
fn removes_it(path: &Path) -> io::Result<bool> {
    owner_only::remove_access_list(path)?;
    Ok(one_caller_leaves_the_list(&fs::metadata(path)?))
}

#[cfg(target_os = "macos")]
fn leaves_it(path: &Path) -> io::Result<bool> {
    Ok(one_caller_leaves_the_list(&fs::metadata(path)?))
}

#[cfg(target_os = "macos")]
fn opens_then_removes_the_list(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    owner_only::remove_access_list(path)?;
    Ok(file)
}

/// Another file can call this function.
#[cfg(target_os = "macos")]
pub(crate) fn checks_only_the_mode(meta: &Metadata) -> bool {
    MetadataExt::mode(meta) & 0o077 == 0
}

#[cfg(target_os = "macos")]
fn removes_the_list_before_checking(path: &Path) -> io::Result<bool> {
    owner_only::remove_access_list(path)?;
    Ok(checks_only_the_mode(&fs::metadata(path)?))
}

#[cfg(unix)]
fn keeps_the_file_builder(dir: &Path) -> io::Result<()> {
    let mut builder = OpenOptions::new();
    #[cfg(target_os = "linux")]
    let mut builder = DirBuilder::new();
    #[cfg(target_os = "macos")]
    owner_only::create_private_dir_where_kept(dir)?;
    builder.mode(0o700);
    Ok(())
}

#[cfg(target_os = "macos")]
fn is_private_by_mode(meta: Metadata) -> bool {
    meta.mode() & 0o077 == 0
}

#[cfg(target_os = "macos")]
fn removes_the_list_before_calling(path: &Path) -> io::Result<bool> {
    owner_only::remove_access_list(path)?;
    Ok(is_private_by_mode(fs::metadata(path)?))
}

#[cfg(target_os = "macos")]
fn passes_the_check_without_removing_the_list(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(is_private_by_mode)
}

struct Store;

#[cfg(target_os = "macos")]
impl Store {
    fn is_private(&self, meta: &Metadata) -> bool {
        meta.mode() & 0o077 == 0
    }

    fn removes_the_list(&self, path: &Path) -> io::Result<bool> {
        owner_only::remove_access_list(path)?;
        Ok(self.is_private(&fs::metadata(path)?))
    }
}

#[cfg(target_os = "macos")]
fn leaves_the_list(store: &Store, path: &Path) -> io::Result<bool> {
    Ok(store.is_private(&fs::metadata(path)?))
}

#[cfg(target_os = "macos")]
fn has_a_caller_by_another_name(meta: &Metadata) -> bool {
    meta.mode() & 0o077 == 0
}

#[cfg(target_os = "macos")]
fn removes_the_list_before_the_check(path: &Path) -> io::Result<bool> {
    owner_only::remove_access_list(path)?;
    Ok(has_a_caller_by_another_name(&fs::metadata(path)?))
}

#[cfg(target_os = "macos")]
fn checks_by_another_name(path: &Path) -> io::Result<bool> {
    use self::has_a_caller_by_another_name as is_private;
    Ok(is_private(&fs::metadata(path)?))
}

#[cfg(unix)]
fn compares_all_permissions(meta: &Metadata) -> bool {
    meta.mode() & 0o777 == 0o600
}

#[cfg(unix)]
fn compares_the_special_bits_too(meta: &Metadata) -> bool {
    0o700 != 0o7777 & meta.mode()
}

#[cfg(target_os = "macos")]
fn is_given_out(meta: &Metadata) -> bool {
    meta.mode() & 0o077 == 0
}

#[cfg(target_os = "macos")]
pub fn removes_the_list_and_gives_out_the_check(path: &Path) -> io::Result<fn(&Metadata) -> bool> {
    owner_only::remove_access_list(path)?;
    Ok(is_given_out)
}

#[cfg(target_os = "macos")]
fn is_stored(meta: &Metadata) -> bool {
    meta.mode() & 0o077 == 0
}

#[cfg(target_os = "macos")]
fn removes_the_list_and_stores_the_check(path: &Path, checks: &mut Vec<Check>) -> io::Result<()> {
    owner_only::remove_access_list(path)?;
    let check = is_stored;
    checks.push(check);
    Ok(())
}

#[cfg(target_os = "macos")]
fn is_kept_by_an_iterator(meta: &Metadata) -> bool {
    meta.mode() & 0o077 == 0
}

#[cfg(target_os = "macos")]
fn removes_the_list_and_gives_out_the_iterator(path: &Path, found: Found) -> io::Result<impl Iterator<Item = Metadata>> {
    owner_only::remove_access_list(path)?;
    Ok(found.filter(is_kept_by_an_iterator))
}

#[cfg(unix)]
fn reads_the_mode_by_a_function_in_parentheses(meta: &Metadata) -> bool {
    (MetadataExt::mode)(meta) & 0o077 == 0
}

#[cfg(unix)]
fn compares_all_permissions_with_zero_by_order(meta: &Metadata) -> bool {
    meta.mode() & 0o777 <= 0
}
