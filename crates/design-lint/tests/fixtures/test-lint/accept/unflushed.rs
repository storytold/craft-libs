//! Atomic writes that count a file in place as written, that nobody waits for, or that need the flush.

use std::io;
use std::path::Path;

use craft_atomic::WriteOptions;

pub fn options() -> WriteOptions {
    WriteOptions::default()
}

pub fn save(path: &Path, bytes: &[u8]) -> io::Result<()> {
    match craft_atomic::atomic_write(path, bytes) {
        Err(e) if craft_atomic::written_but_not_flushed(&e) => Ok(()),
        written => written,
    }
}

pub fn save_and_warn(path: &Path, bytes: &[u8]) -> io::Result<()> {
    crate::accept_unflushed(craft_atomic::atomic_write(path, bytes))
}

pub fn save_cache(path: &Path, bytes: &[u8]) {
    let _ = craft_atomic::atomic_write(path, bytes);
    let _ = craft_atomic::atomic_write_with(path, |file| {
        io::Write::write_all(file, b"cache")?;
        io::Write::write_all(file, bytes)
    });
    let _ = (craft_atomic::atomic_write(path, bytes));
    let _ = (craft_atomic::atomic_write(path, bytes)).ok();
    let _: io::Result<()> = craft_atomic::atomic_write(path, bytes);
    _ = craft_atomic::atomic_write(path, bytes);
}

pub fn save_through(write: &dyn Fn(&Path, &[u8]) -> io::Result<()>, path: &Path) -> io::Result<()> {
    write(path, b"")
}

pub fn save_plain(path: &Path) -> io::Result<()> {
    save_through(&craft_atomic::atomic_write, path)
}

pub fn revoke(path: &Path) -> io::Result<()> {
    // atomic/unflushed: allow(a permission taken back must outlast a power loss)
    craft_atomic::atomic_write(path, b"{}")
}

// atomic/unflushed: allow(both files must outlast a power loss)
pub fn revoke_both(a: &Path, b: &Path) -> io::Result<()> {
    craft_atomic::atomic_write(a, b"{}")?;
    craft_atomic::atomic_write(b, b"{}")
}

/// Another crate's function of the same name.
fn write_new(path: &Path) -> io::Result<()> {
    std::fs::write(path, b"")
}

pub fn touch(path: &Path, archive: &crate::Archive) -> io::Result<()> {
    write_new(path)?;
    archive.write_new(path)
}

#[cfg(test)]
trait Saves {
    fn save(&self, path: &Path) -> io::Result<()> {
        craft_atomic::atomic_write(path, b"")
    }

    fn save_new(&self, path: &Path) -> io::Result<()> {
        use craft_atomic::write_new;

        fn put(path: &Path) -> io::Result<()> {
            craft_atomic::atomic_write(path, b"")
        }
        put(path).and_then(|()| write_new(path, b""))
    }
}

pub struct Store;

impl Store {
    #[cfg(test)]
    fn save(&self, path: &Path) -> io::Result<()> {
        use craft_atomic::write_new;

        fn put(path: &Path) -> io::Result<()> {
            craft_atomic::atomic_write(path, b"")
        }
        put(path).and_then(|()| write_new(path, b""))
    }
}

pub trait Files {
    #[cfg(test)]
    fn save(&self, path: &Path) -> io::Result<()> {
        use craft_atomic::write_new;

        fn put(path: &Path) -> io::Result<()> {
            craft_atomic::atomic_write(path, b"")
        }
        put(path).and_then(|()| write_new(path, b""))
    }
}

#[cfg(test)]
fn save_in_a_test(path: &Path) -> io::Result<()> {
    use craft_atomic::write_new;

    write_new(path, b"")
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_atomic::write_new;

    #[test]
    fn a_test_may_expect_the_flush() {
        craft_atomic::atomic_write(&std::env::temp_dir().join("a"), b"").unwrap();
    }
}
