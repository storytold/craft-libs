//! Written for this test: files of a held folder used through it, and paths that lead to no held folder.

use cap_primitives::fs::{self, open_dir};
use std::path::Path;

fn sha256(folder: &Folder, path: &Path) -> io::Result<Option<String>> {
    Ok(folder.read_file(path, MAX_FILE_BYTES)?.map(|bytes| sha256_hex(&bytes)))
}

fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

impl FontStore {
    fn install(&self, dir: &str, files: &[OwnFile]) -> Result<(), Error> {
        let folder = self.dir.join(dir);
        // The folder is not open yet.
        let listed = std::fs::read(folder.join("listed.json"))?;
        let held = match Folder::hold(&folder) {
            Err(_) if is_link(&folder) => return Err(Error::InTheWay(folder)),
            held => held.map_err(io("opening the family folder"))?,
        };
        for f in files {
            let path = folder.join(&f.name);
            if held.find(&path).is_ok_and(|m| m.is_dir()) {
                return Err(Error::InTheWay(path));
            }
            if sha256(&held, &path).ok().flatten().as_ref() != Some(&f.sha256) {
                held.move_in(&f.staged, &path)?;
            }
        }
        // A look at the folder's own path, and files of other folders.
        if is_link(&folder) || !folder.is_dir() {
            return Err(Error::InTheWay(folder));
        }
        std::fs::write(self.dir.join("manifest.json"), listed)?;
        std::fs::create_dir_all(self.dir.join("other").join("folder"))?;
        Ok(())
    }

    fn remove(&self, folder: &Path) -> io::Result<()> {
        let held = Folder::hold(folder)?;
        let empty = held.file_names()?.is_empty();
        // Windows does not delete a folder that is held open.
        drop(held);
        if empty { std::fs::remove_dir_all(folder) } else { Ok(()) }
    }

    /// Another local has the folder's name in the block.
    fn copy(&self, folder: &Path) -> io::Result<()> {
        let held = Folder::hold(folder)?;
        {
            let folder = self.dir.join("copies");
            std::fs::write(folder.join("font.ttf"), held.read()?)?;
        }
        Ok(())
    }

    /// A folder that is used by path.
    fn by_path(&self, folder: PathBuf) -> io::Result<Vec<u8>> {
        let store = Folder::ByPath(folder.clone());
        store.create()?;
        std::fs::read(folder.join("font.ttf"))
    }

    /// `fs` is not `std::fs` in this file.
    fn child(&self, folder: &Dir, name: &str) -> io::Result<File> {
        fs::open(&folder.file, folder.path().join(name))
    }
}

/// Tests change the disk behind the store on purpose.
#[cfg(test)]
mod tests {
    #[test]
    fn a_file_that_changed_is_repaired() {
        let folder = root().join("family");
        let held = Folder::hold(&folder).unwrap();
        std::fs::write(folder.join("font.ttf"), b"damaged").unwrap();
        assert!(held.repair());
    }
}
