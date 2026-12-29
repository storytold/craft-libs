//! Written for this test after craft-font-store's `store/own.rs`: files read by path while their folder is held open.

use std::fs;
use std::fs::File;
use std::path::Path;

/// A function that reads the path it takes is the caller's read.
fn sha256(path: &Path) -> io::Result<String> {
    let bytes = std::fs::read(path)?;
    Ok(sha256_hex(&bytes))
}

fn names(folder: &Path) -> io::Result<Vec<OsString>> {
    Ok(std::fs::read_dir(folder)?.flatten().map(|e| e.file_name()).collect())
}

fn first_sha256(folder: &Path) -> Option<String> {
    sha256(&folder.join("first.ttf")).ok()
}

impl FontStore {
    fn install(&self, dir: &str, files: &[OwnFile]) -> Result<(), Error> {
        let folder = self.dir.join(dir);
        let held = match Folder::hold(&folder) {
            Err(_) if is_link(&folder) => return Err(Error::InTheWay(folder)),
            held => held.map_err(io("opening the family folder"))?,
        };
        for f in files {
            let path = folder.join(&f.name);
            if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
                return Err(Error::InTheWay(path));
            }
            if sha256(&folder.join(&f.name)).ok().as_ref() != Some(&f.sha256) {
                held.move_in(&f.staged, &path)?;
            }
        }
        let old = names(&folder)?;
        let first = first_sha256(&folder);
        self.finish(old, first)
    }

    fn remove(&self, own: bool, folder: PathBuf, names: &[String]) -> Result<(), Error> {
        let held = if own { Folder::hold(&folder).map_err(io("removing"))? } else { Folder::ByPath(folder.clone()) };
        for name in names {
            let (from, to) = (folder.join(name), self.aside(name));
            if from.is_file() {
                std::fs::rename(&from, &to)?;
            }
        }
        held.remove_if_empty();
        Ok(())
    }

    fn write(&self, stage: &Stage, bytes: &[u8]) -> io::Result<()> {
        if let Ok(opened) = open_stage(&stage.dir) {
            let mut file = File::options().write(true).create_new(true).open(stage.dir.join("font.part"))?;
            file.write_all(bytes)?;
            fs::remove_file(opened.path().join("font.old"))?;
        }
        Ok(())
    }

    fn read(&self, folder: &Folder) -> io::Result<Vec<u8>> {
        let path = folder.path();
        fs::read(path.join("font.ttf"))
    }
}

struct Commit {
    folder: Folder,
}

impl Commit {
    fn undo(&self, name: &str) {
        let dest = self.folder.path().join(name);
        let _ = std::fs::remove_file(dest);
    }
}
