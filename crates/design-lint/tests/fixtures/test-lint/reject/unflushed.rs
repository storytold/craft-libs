//! Atomic writes whose caller reports a failed save when only the folder could not be flushed.

use std::io;
use std::path::Path;

use craft_atomic::{NewFilePermissions, WriteOptions, write_new as create};

pub fn save(path: &Path, bytes: &[u8]) -> Result<(), String> {
    craft_atomic::atomic_write(path, bytes).map_err(|e| e.to_string())
}

pub fn add(path: &Path, bytes: &[u8]) -> io::Result<()> {
    create(path, bytes)
}

struct Store {
    dir: std::path::PathBuf,
}

impl Store {
    fn save(&self, bytes: &[u8]) -> bool {
        let options = WriteOptions::default().with_new_file_permissions(NewFilePermissions::Private);
        let saved = options.atomic_write(&self.dir.join("store.json"), bytes);
        saved.is_ok()
    }
}

pub fn passes_on(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let _ = Some(craft_atomic::atomic_write(path, bytes)?);
    Ok(())
}

pub fn add_with_options(path: &Path, bytes: &[u8]) -> io::Result<()> {
    WriteOptions::default().write_new(path, bytes)?;
    WriteOptions::atomic_write(WriteOptions::default(), path, bytes)
}

pub trait Saves {
    fn save(&self, path: &Path) -> io::Result<()> {
        craft_atomic::atomic_write(path, b"")
    }
}

pub fn passes_on_from_a_wildcard(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let _: () = (craft_atomic::atomic_write(path, bytes)?);
    _ = craft_atomic::atomic_write(path, bytes)?;
    _ = crate::after(craft_atomic::atomic_write(path, bytes)?)();
    Ok(())
}
