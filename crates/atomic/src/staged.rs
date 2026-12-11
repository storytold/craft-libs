//! Deferred publication of an encoded file relative to an open directory.
use cap_std::{ambient_authority, fs::Dir};
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io,
    path::{Component, Path},
};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
/// How committing a prepared file treats an existing destination.
pub enum PublishMode {
    /// Replace an existing regular file, or create a new one.
    Replace,
    /// Publish only if the destination name is still free.
    CreateNew,
}

/// The private sibling and its directory stay open until commit or drop. Publish encoded dependencies
/// first and their referring document last. Replacement is atomic. Exclusive creation on a volume
/// without no-replace rename or hard links reserves the new name before copying into it.
pub struct StagedFile {
    dir: Dir,
    name: OsString,
    temp: OsString,
    file: File,
    mode: PublishMode,
    cleanup: bool,
}

impl StagedFile {
    /// Write and synchronize a sibling file for later publication.
    pub fn prepare(path: &Path, mode: PublishMode, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<Self> {
        let name = path.file_name().ok_or_else(invalid)?;
        if !path.as_os_str().as_encoded_bytes().ends_with(name.as_encoded_bytes()) {
            return Err(invalid());
        }
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let dir = Dir::open_ambient_dir(parent, ambient_authority())?;
        Self::stage(dir, name, mode, write)
    }
    /// All name lookups, cleanup and publication stay relative to this directory, even if it moves.
    pub fn prepare_at(directory: &File, name: &OsStr, mode: PublishMode, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<Self> {
        Self::stage(Dir::from_std_file(directory.try_clone()?), name, mode, write)
    }
    fn stage(dir: Dir, name: &OsStr, mode: PublishMode, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<Self> {
        if !matches!(Path::new(name).components().next(),Some(Component::Normal(one)) if one==name) {
            return Err(invalid());
        }
        let previous = target_metadata(&dir, name, mode)?;
        let (temp, file) = create(&dir, name, previous.is_some())?;
        let stage = Self { dir, name: name.to_owned(), temp, file, mode, cleanup: true };
        write(&mut stage.file.try_clone()?)?;
        super::sync_file(&stage.file)?;
        Ok(stage)
    }
    /// Publish the prepared bytes and flush the directory where supported.
    pub fn commit(mut self) -> io::Result<()> {
        if !self.owns(&self.temp, &self.file)? {
            return Err(io::Error::other("the staged file changed before publication"));
        }
        let previous = target_metadata(&self.dir, &self.name, self.mode)?;
        if self.mode == PublishMode::Replace {
            #[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
            {
                let fd = self.dir.try_clone()?.into_std_file().into();
                super::acl::drop_inherited_acl(&self.file, previous.is_some())?;
                super::anchored::keep_permissions_at(&fd, &self.name, &self.file, Path::new(&self.name), Path::new(&self.name))?;
                #[cfg(target_os = "macos")]
                super::anchored::keep_attributes_at(&fd, &self.name, &self.file)?;
            }
            #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple")))]
            if let Some(previous) = previous {
                if self.file.metadata()?.permissions() != previous.permissions() {
                    self.file.set_permissions(previous.permissions())?;
                }
                #[cfg(windows)]
                super::keep_attributes(&self.file, Some((Path::new(&self.name), &previous)))?;
            }
            super::sync_file(&self.file)?;
            #[cfg(windows)]
            {
                let parent = windows_directory_path(&self.dir)?;
                std::fs::rename(parent.join(&self.temp), parent.join(&self.name))?;
            }
            #[cfg(not(windows))]
            self.dir.rename(&self.temp, &self.dir, &self.name)?;
        } else {
            self.publish_new()?;
        }
        self.cleanup = false;
        #[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
        {
            let fd = self.dir.try_clone().map_err(|e| super::written_error(e, Path::new(&self.name)))?.into_std_file().into();
            super::anchored::flushed(super::anchored::flush_folder(&fd), Path::new(&self.name))?;
        }
        Ok(())
    }

    #[cfg(windows)]
    fn publish_new(&self) -> io::Result<()> {
        let parent = windows_directory_path(&self.dir)?;
        renamore::rename_exclusive(parent.join(&self.temp), parent.join(&self.name))
    }

    #[cfg(not(windows))]
    fn publish_new(&self) -> io::Result<()> {
        #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
        {
            use rustix::{
                fs::{RenameFlags, renameat_with},
                io::Errno,
            };
            match renameat_with(&self.dir, &self.temp, &self.dir, &self.name, RenameFlags::NOREPLACE) {
                Ok(()) => return Ok(()),
                // Apple filesystems can return ENOTSUP separately from EOPNOTSUPP.
                Err(error) if [Errno::NOSYS, Errno::NOTSUP, Errno::OPNOTSUPP, Errno::INVAL].contains(&error) => {}
                Err(error) => return Err(error.into()),
            }
        }

        match self.dir.hard_link(&self.temp, &self.dir, &self.name) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Err(error),
            Err(_) => self.copy_new()?,
        }
        self.remove(&self.temp).map_err(|error| super::written_error(error, Path::new(&self.name)))
    }

    #[cfg(any(not(windows), test))]
    pub(super) fn copy_new(&self) -> io::Result<()> {
        let mut source = self.dir.open(&self.temp)?.into_std();
        if !same_file(&source, &self.file)? {
            return Err(io::Error::other("the staged file changed before publication"));
        }

        let permissions = self.file.metadata()?.permissions();
        let mut options = cap_std::fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            use std::os::unix::fs::PermissionsExt;
            options.mode(permissions.mode());
        }
        let mut destination = self.dir.open_with(&self.name, &options)?.into_std();
        let result = (|| {
            io::copy(&mut source, &mut destination)?;
            if destination.metadata()?.permissions() != permissions {
                destination.set_permissions(permissions)?;
            }
            super::sync_file(&destination)
        })();
        if result.is_err() && self.owns(&self.name, &destination)? {
            self.remove(&self.name)?;
        }
        result
    }

    fn remove(&self, name: &OsStr) -> io::Result<()> {
        #[cfg(windows)]
        return std::fs::remove_file(windows_directory_path(&self.dir)?.join(name));
        #[cfg(not(windows))]
        self.dir.remove_file(name)
    }

    fn owns(&self, name: &OsStr, file: &File) -> io::Result<bool> {
        let at = self.dir.symlink_metadata(name)?;
        if !at.is_file() {
            return Ok(false);
        }
        #[cfg(unix)]
        {
            use cap_std::fs::MetadataExt;
            use std::os::unix::fs::MetadataExt as StdExt;
            let file = file.metadata()?;
            Ok(at.dev() == file.dev() && at.ino() == file.ino())
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            same_file(&windows_entry(&self.dir, name, File::options().access_mode(0))?, file)
        }
    }
}
#[cfg(windows)]
fn windows_entry(dir: &Dir, name: &OsStr, options: &mut std::fs::OpenOptions) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    options.custom_flags(OPEN_REPARSE_POINT).open(windows_directory_path(dir)?.join(name))
}

#[cfg(windows)]
fn windows_directory_path(dir: &Dir) -> io::Result<std::path::PathBuf> {
    // cap-std 4 strips the verbatim UNC prefix when it builds paths for rename and unlink
    winx::file::get_file_path(&dir.try_clone()?.into_std_file())
}

fn same_file(left: &File, right: &File) -> io::Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let (left, right) = (left.metadata()?, right.metadata()?);
        Ok((left.dev(), left.ino()) == (right.dev(), right.ino()))
    }
    #[cfg(windows)]
    {
        let id = |file: &File| {
            winapi_util::file::information(winapi_util::HandleRef::from_file(file)).map(|info| (info.volume_serial_number(), info.file_index()))
        };
        Ok(super::same_file_id(id(left)?, id(right)?))
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "expected a single file name")
}
fn target_metadata(dir: &Dir, name: &OsStr, mode: PublishMode) -> io::Result<Option<std::fs::Metadata>> {
    match dir.symlink_metadata(name) {
        Ok(_) if mode == PublishMode::CreateNew => Err(io::ErrorKind::AlreadyExists.into()),
        Ok(m) if !m.is_file() => Err(invalid()),
        Ok(_) => {
            #[cfg(unix)]
            let target = {
                use rustix::fs::{Mode, OFlags, openat};
                let flags = OFlags::WRONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC;
                File::from(openat(dir, name, flags, Mode::empty())?)
            };
            #[cfg(windows)]
            let target = windows_entry(dir, name, File::options().write(true))?;
            let metadata = target.metadata()?;
            if !metadata.is_file() {
                return Err(invalid());
            }
            Ok(Some(metadata))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
fn create(dir: &Dir, name: &OsStr, exists: bool) -> io::Result<(OsString, File)> {
    super::anchored::create_stage(&dir.try_clone()?.into_std_file().into(), name, exists)
}
#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple")))]
fn create(dir: &Dir, name: &OsStr, _exists: bool) -> io::Result<(OsString, File)> {
    for _ in 0..8 {
        let temp = OsString::from(super::temp_name(&name.to_string_lossy()));
        match dir.open_with(&temp, cap_std::fs::OpenOptions::new().write(true).create_new(true)) {
            Ok(f) => return Ok((temp, f.into_std())),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}
impl Drop for StagedFile {
    fn drop(&mut self) {
        if self.cleanup && self.owns(&self.temp, &self.file).unwrap_or(false) {
            let _ = self.remove(&self.temp);
        }
    }
}
