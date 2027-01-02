use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};

use crate::files::{self, Probe, encode_path};
use crate::{Catalog, Error, Result, at};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanMode {
    Incremental,
    /// Re-probe and hash every identified file in the online roots.
    Rebuild,
}

#[derive(Debug, Default)]
pub struct ScanReport {
    pub probed: usize,
    pub reused: usize,
    pub offline_roots: Vec<PathBuf>,
    pub rejected: Vec<(PathBuf, String)>,
}

impl Catalog {
    /// Refresh the complete set of designated roots in one transaction. Removing a
    /// designation forgets its rows. An absent designated root keeps its inventory.
    pub fn scan(&mut self, roots: &[PathBuf], mode: ScanMode, mut cancelled: impl FnMut() -> bool) -> Result<ScanReport> {
        let roots = designated(roots)?;
        let boundaries: BTreeSet<_> = roots.iter().map(|(root, resolved)| resolved.as_ref().unwrap_or(root).clone()).collect();
        let tx = self.db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS designated(root BLOB PRIMARY KEY);
            CREATE TEMP TABLE IF NOT EXISTS seen(path BLOB PRIMARY KEY);
            CREATE TEMP TABLE IF NOT EXISTS updates AS SELECT * FROM files WHERE 0;
            DELETE FROM designated;",
        )?;
        let mut report = ScanReport::default();
        for (root, physical) in roots {
            let key = encode_path(&root);
            tx.execute("INSERT INTO designated VALUES(?)", [&key])?;
            let Some(physical) = physical else {
                report.offline_roots.push(root);
                continue;
            };
            let previous_mount = tx.query_row("SELECT mount FROM mounts WHERE root=?", [&key], |r| r.get(0)).optional()?;
            if let Some(bytes) = previous_mount {
                let mount = files::decode_path(bytes)?;
                if !at(&mount, files::mount_present(&mount))? {
                    report.offline_roots.push(root);
                    continue;
                }
            }
            let mount = at(&physical, files::mount_for(&physical))?;
            let mut scan = RootScan { tx: &tx, key: &key, mode, cancelled: &mut cancelled, report: &mut report };
            scan.walk(&root, &physical, &self.path, &boundaries)?;
            if let Some(mount) = mount {
                if !at(&mount, files::mount_present(&mount))? {
                    return Err(changed(&root));
                }
                tx.execute("INSERT OR REPLACE INTO mounts VALUES(?,?)", params![key, encode_path(&mount)])?;
            }
        }
        check_cancel(&mut cancelled)?;
        tx.execute("DELETE FROM files WHERE root NOT IN (SELECT root FROM designated)", [])?;
        tx.execute("DELETE FROM mounts WHERE root NOT IN (SELECT root FROM designated)", [])?;
        tx.commit()?;
        Ok(report)
    }

    /// Forget which filesystem designated folder `root` was on, so the next scan takes the folder
    /// as it is then. For a person who chose to use the ordinary directory a disconnected drive
    /// left at its mountpoint. The last inventory stays until that scan, which replaces it. A
    /// folder the catalog doesn't know is left alone.
    pub fn forget_mount(&self, root: &Path) -> Result<()> {
        let root: PathBuf = root.components().collect();
        self.db.execute("DELETE FROM mounts WHERE root=?", [encode_path(&root)])?;
        Ok(())
    }
}

fn designated(paths: &[PathBuf]) -> Result<Vec<(PathBuf, Option<PathBuf>)>> {
    let mut roots = Vec::new();
    let mut effective = BTreeSet::new();
    for path in paths {
        if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
            return Err(Error::Invalid(format!("expected an absolute designated folder: {}", path.display())));
        }
        let root: PathBuf = path.components().collect();
        let physical = match fs::symlink_metadata(&root) {
            Ok(m) if m.is_dir() => Some(at(&root, fs::canonicalize(&root))?),
            Ok(_) => return Err(Error::Invalid(format!("expected a directory: {}", root.display()))),
            Err(e) if files::absent_root(&e) => None,
            Err(e) => return at(&root, Err(e)),
        };
        let resolved = physical.as_ref().unwrap_or(&root);
        if !effective.insert(resolved.clone()) {
            continue;
        }
        roots.push((root, physical));
    }
    Ok(roots)
}

struct RootScan<'a> {
    tx: &'a Transaction<'a>,
    key: &'a [u8],
    mode: ScanMode,
    cancelled: &'a mut dyn FnMut() -> bool,
    report: &'a mut ScanReport,
}

impl RootScan<'_> {
    fn walk(&mut self, root: &Path, physical: &Path, database: &Path, boundaries: &BTreeSet<PathBuf>) -> Result<()> {
        self.tx.execute_batch("DELETE FROM seen; DELETE FROM updates;")?;
        let mut dirs = vec![PathBuf::new()];
        while let Some(relative_dir) = dirs.pop() {
            check_cancel(self.cancelled)?;
            let directory = root.join(&relative_dir);
            let before = at(&directory, fs::symlink_metadata(&directory))?;
            if !before.is_dir() {
                return Err(changed(&directory));
            }
            for entry in at(&directory, fs::read_dir(&directory))? {
                check_cancel(self.cancelled)?;
                let entry = at(&directory, entry)?;
                let relative = relative_dir.join(entry.file_name());
                let path = entry.path();
                let kind = at(&path, entry.file_type())?;
                if kind.is_dir() {
                    if !boundaries.contains(&physical.join(&relative)) {
                        dirs.push(relative);
                    }
                } else if kind.is_file()
                    && !entry.file_name().to_str().is_some_and(|n| n.starts_with(crate::writer::STAGING_PREFIX))
                    && !is_index_file(&physical.join(&relative), database)
                {
                    self.visit(&path, &relative)?;
                }
            }
            ensure_same(&directory, &at(&directory, files::stamp(&before))?)?;
        }
        self.tx.execute("INSERT OR REPLACE INTO files SELECT * FROM updates", [])?;
        self.tx.execute("DELETE FROM files WHERE root=? AND path NOT IN (SELECT path FROM seen)", [self.key])?;
        Ok(())
    }

    fn visit(&mut self, path: &Path, relative: &Path) -> Result<()> {
        let key = encode_path(relative);
        let meta = at(path, fs::symlink_metadata(path))?;
        if !meta.is_file() {
            return Err(changed(path));
        }
        let stamp = at(path, files::stamp(&meta))?;
        if self.mode == ScanMode::Incremental {
            let mut query = self.tx.prepare_cached("SELECT 1 FROM files WHERE root=? AND path=? AND stamp=?")?;
            if query.query_row(params![self.key, key, stamp], |_| Ok(())).optional()?.is_some() {
                self.report.reused += 1;
                self.tx.prepare_cached("INSERT INTO seen VALUES(?)")?.execute([&key])?;
                return Ok(());
            }
        }

        self.report.probed += 1;
        let mut file = at(path, files::open_media(path))?;
        let (identity, media, digest) = match at(path, files::probe(&file))? {
            Probe::Ignored => (None, None, None),
            Probe::Invalid(reason) => {
                ensure_same(path, &stamp)?;
                self.report.rejected.push((path.to_owned(), reason));
                // Retry malformed or unsupported media on a later scan.
                return Ok(());
            }
            Probe::Media(id, info) => {
                let hash = match files::digest(&mut file, &mut self.cancelled) {
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(Error::Cancelled),
                    result => at(path, result)?,
                };
                (Some(id.key()), Some(serde_json::to_string(&info)?), Some(hash))
            }
        };
        ensure_same(path, &stamp)?;
        let mut upsert = self.tx.prepare_cached("INSERT INTO updates(root,path,stamp,identity,media,digest) VALUES(?,?,?,?,?,?)")?;
        upsert.execute(params![self.key, key, stamp, identity, media, digest])?;
        self.tx.prepare_cached("INSERT INTO seen VALUES(?)")?.execute([key])?;
        Ok(())
    }
}

fn is_index_file(path: &Path, database: &Path) -> bool {
    if path.parent() != database.parent() {
        return false;
    }
    ["", "-journal", "-shm", "-wal"].iter().any(|suffix| {
        let mut name = database.as_os_str().to_owned();
        name.push(suffix);
        path.as_os_str() == name
    })
}

fn check_cancel(cancelled: &mut dyn FnMut() -> bool) -> Result<()> {
    if cancelled() { Err(Error::Cancelled) } else { Ok(()) }
}

fn ensure_same(path: &Path, before: &str) -> Result<()> {
    let meta = at(path, fs::symlink_metadata(path))?;
    if at(path, files::stamp(&meta))? != before { Err(changed(path)) } else { Ok(()) }
}

fn changed(path: &Path) -> Error {
    Error::File { path: path.to_owned(), source: io::Error::other("folder or file changed during scan; retry") }
}
