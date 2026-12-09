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
/// first and their referring document last. Each individual publication is atomic.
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
        let exists = target_exists(&dir, name, mode)?;
        let (temp, file) = create(&dir, name, exists)?;
        let stage = Self { dir, name: name.to_owned(), temp, file, mode, cleanup: true };
        write(&mut stage.file.try_clone()?)?;
        super::sync_file(&stage.file)?;
        Ok(stage)
    }
    /// Publish the prepared bytes and flush the directory where supported.
    pub fn commit(mut self) -> io::Result<()> {
        if !self.owns_stage()? {
            return Err(io::Error::other("the staged file changed before publication"));
        }
        let exists = target_exists(&self.dir, &self.name, self.mode)?;
        if self.mode == PublishMode::Replace {
            #[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
            {
                let fd = self.dir.try_clone()?.into_std_file().into();
                super::acl::drop_inherited_acl(&self.file, exists)?;
                super::anchored::keep_permissions_at(&fd, &self.name, &self.file, Path::new(&self.name), Path::new(&self.name))?;
                #[cfg(target_os = "macos")]
                super::anchored::keep_attributes_at(&fd, &self.name, &self.file)?;
            }
            #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple")))]
            if exists {
                self.file.set_permissions(self.dir.open(&self.name)?.into_std().metadata()?.permissions())?;
            }
            super::sync_file(&self.file)?;
            self.dir.rename(&self.temp, &self.dir, &self.name)?;
        } else {
            // The link creates the name exclusively, including when another writer wins the race.
            self.dir.hard_link(&self.temp, &self.dir, &self.name)?;
            self.dir.remove_file(&self.temp).map_err(|e| super::written_error(e, Path::new(&self.name)))?;
        }
        self.cleanup = false;
        #[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
        {
            let fd = self.dir.try_clone()?.into_std_file().into();
            super::anchored::flushed(super::anchored::flush_folder(&fd), Path::new(&self.name))?;
        }
        Ok(())
    }

    fn owns_stage(&self) -> io::Result<bool> {
        let at = self.dir.symlink_metadata(&self.temp)?;
        if !at.is_file() {
            return Ok(false);
        }
        #[cfg(unix)]
        {
            use cap_std::fs::MetadataExt;
            use std::os::unix::fs::MetadataExt as StdExt;
            let file = self.file.metadata()?;
            Ok(at.dev() == file.dev() && at.ino() == file.ino())
        }
        #[cfg(windows)]
        {
            let at = self.dir.open(&self.temp)?.into_std();
            let id =
                |f: &File| winapi_util::file::information(winapi_util::HandleRef::from_file(f)).map(|v| (v.volume_serial_number(), v.file_index()));
            Ok(id(&at)? == id(&self.file)?)
        }
    }
}
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "expected a single file name")
}
fn target_exists(dir: &Dir, name: &OsStr, mode: PublishMode) -> io::Result<bool> {
    match dir.symlink_metadata(name) {
        Ok(_) if mode == PublishMode::CreateNew => Err(io::ErrorKind::AlreadyExists.into()),
        Ok(m) if !m.is_file() => Err(invalid()),
        Ok(_) => {
            dir.open_with(name, cap_std::fs::OpenOptions::new().write(true))?;
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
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
        if self.cleanup && self.owns_stage().unwrap_or(false) {
            let _ = self.dir.remove_file(&self.temp);
        }
    }
}
