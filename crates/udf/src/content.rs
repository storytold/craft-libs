//! The tree of a bridge image after its first directory: the directories and files a computer sees
//! in the root beside it. They are laid out after the first directory's files, so those stay where
//! they are with or without this content: for every directory its UDF file entry, its file
//! identifiers and its ISO 9660 directory, then the files' entries, then their data.
//!
//! ECMA-167 3rd edition (4/14.4 file identifier descriptor, 4/14.9 file entry, 4/14.14.1 short
//! allocation descriptor), OSTA UDF 1.02 (2.1.1 compressed Unicode identifiers), ECMA-119 4th
//! edition (6.8 directory hierarchy, 6.9 path table, 7.5 and 7.6 identifiers, 9.1 directory record).

use std::collections::{BTreeMap, BTreeSet};

use crate::desc::{self, EntryInfo, Extent, Fid};
use crate::iso9660::{self, DirEntry, PathEntry};
use crate::{Error, ImageFile, Source, add_u32, invalid_input, sectors_for};

/// The longest file an ISO 9660 directory record describes in one extent (a 32-bit data length).
const MAX_FILE_BYTES: u64 = u32::MAX as u64;
/// The deepest directory below the root: an ISO 9660 hierarchy has at most eight levels, the root
/// being the first (ECMA-119 6.8.2.1).
const MAX_DEPTH: usize = 7;
/// The most directories and the most files (a path table's parent numbers have 16 bits).
const MAX_ENTRIES: usize = 60_000;

/// A directory of the content.
pub(crate) struct Dir {
    pub(crate) name: String,
    /// Its ISO 9660 name (level 1, unique in its directory).
    iso_name: String,
    /// The directory it is in (`None`: the root).
    parent: Option<usize>,
    dirs: Vec<usize>,
    files: Vec<usize>,
    /// Partition blocks of its file entry, its file identifiers and its ISO 9660 directory.
    fe_lbn: u32,
    fids_lbn: u32,
    fids_len: usize,
    iso_lbn: u32,
    iso_size: u64,
    unique_id: u64,
}

/// A file of the content.
pub(crate) struct File {
    name: String,
    iso_name: String,
    pub(crate) source: Source,
    pub(crate) size: u64,
    fe_lbn: u32,
    pub(crate) data_lbn: u32,
    unique_id: u64,
}

/// The content as a tree, with where everything goes once [`Content::layout`] has run.
#[derive(Default)]
pub(crate) struct Content {
    pub(crate) dirs: Vec<Dir>,
    pub(crate) files: Vec<File>,
    root_dirs: Vec<usize>,
    root_files: Vec<usize>,
}

/// What the content's directories point back to: the root directory's file entry and its ISO 9660
/// directory.
#[derive(Clone, Copy)]
pub(crate) struct RootRefs {
    /// The partition's first sector.
    pub(crate) partition_start: u32,
    /// The root's UDF file entry, a partition block.
    pub(crate) root_fe_lbn: u32,
    /// The root's ISO 9660 directory: its sector and size in bytes.
    pub(crate) root_iso: (u32, u64),
    /// The ISO 9660 date of the records.
    pub(crate) date: [u8; 7],
    /// The UDF time of the entries.
    pub(crate) unix_time: i64,
}

/// Refuses a name UDF and ISO 9660 cannot hold as a path component.
pub(crate) fn check_name(name: &str, path: &str) -> Result<(), Error> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['\\', '\0']) || desc::fid_len(Some(name)).is_err() {
        return Err(invalid_input(format!("{path:?} has a name that cannot be written")));
    }
    Ok(())
}

/// Refuses a file of `size` bytes that one ISO 9660 directory record cannot describe: its data length
/// has 32 bits (ECMA-119 9.1.4), so a file of 4 GiB minus one byte is the largest.
pub(crate) fn check_size(size: u64, path: &str) -> Result<(), Error> {
    if size > MAX_FILE_BYTES {
        return Err(invalid_input(format!("{path:?} is 4 GiB or more, too large for ISO 9660")));
    }
    Ok(())
}

/// `wanted` when no name in `taken` is the same, else the name with its end replaced by a number.
fn unique_iso_name(wanted: &str, taken: &BTreeSet<String>) -> String {
    if !taken.contains(wanted) {
        return wanted.to_string();
    }
    let (base, extension) = match wanted.rfind('.') {
        Some(dot) => wanted.split_at(dot),
        None => (wanted, ""),
    };
    for number in 1_u32..100_000_000 {
        let digits = number.to_string();
        let head: String = base.chars().take(8_usize.saturating_sub(digits.len())).collect();
        let name = format!("{head}{digits}{extension}");
        if !taken.contains(&name) {
            return name;
        }
    }
    wanted.to_string()
}

impl Content {
    /// The tree of `files`. `reserved` are the root's own names (the first directory's), which the
    /// content may not use, compared without regard to ASCII case.
    pub(crate) fn build(files: &[ImageFile], reserved: &[String]) -> Result<Self, Error> {
        let mut tree = Content::default();
        if files.len() > MAX_ENTRIES {
            return Err(invalid_input("too many files"));
        }
        let mut dir_index: BTreeMap<(Option<usize>, String), usize> = BTreeMap::new();
        let mut file_names: BTreeSet<(Option<usize>, String)> = BTreeSet::new();
        for file in files {
            let names: Vec<&str> = file.path.split('/').collect();
            let Some((file_name, folders)) = names.split_last() else {
                continue;
            };
            if folders.len() > MAX_DEPTH {
                return Err(invalid_input(format!("{:?} is more than {MAX_DEPTH} directories deep", file.path)));
            }
            let mut parent = None;
            for folder in folders {
                check_name(folder, &file.path)?;
                let key = (parent, (*folder).to_string());
                let index = match dir_index.get(&key) {
                    Some(index) => *index,
                    None => {
                        let index = tree.dirs.len();
                        if index >= MAX_ENTRIES {
                            return Err(invalid_input("too many directories"));
                        }
                        tree.dirs.push(Dir {
                            name: (*folder).to_string(),
                            iso_name: String::new(),
                            parent,
                            dirs: Vec::new(),
                            files: Vec::new(),
                            fe_lbn: 0,
                            fids_lbn: 0,
                            fids_len: 0,
                            iso_lbn: 0,
                            iso_size: 0,
                            unique_id: 0,
                        });
                        dir_index.insert(key, index);
                        index
                    }
                };
                parent = Some(index);
            }
            check_name(file_name, &file.path)?;
            if !file_names.insert((parent, (*file_name).to_string())) {
                return Err(invalid_input(format!("{:?} is there twice", file.path)));
            }
            let size = file.source.size()?;
            check_size(size, &file.path)?;
            tree.files.push(File {
                name: (*file_name).to_string(),
                iso_name: String::new(),
                source: file.source.clone(),
                size,
                fe_lbn: 0,
                data_lbn: 0,
                unique_id: 0,
            });
            tree.link_file(parent);
        }
        for (parent, name) in &file_names {
            if dir_index.contains_key(&(*parent, name.clone())) {
                return Err(invalid_input(format!("{name:?} is both a directory and a file")));
            }
        }
        tree.link(reserved)?;
        Ok(tree)
    }

    /// Records the file just pushed as a child of `parent`.
    fn link_file(&mut self, parent: Option<usize>) {
        let index = self.files.len().saturating_sub(1);
        match parent.and_then(|parent| self.dirs.get_mut(parent)) {
            Some(dir) => dir.files.push(index),
            None => self.root_files.push(index),
        }
    }

    /// Fills each directory's list of directories, the ISO 9660 names and the sizes that follow from
    /// the names.
    fn link(&mut self, reserved: &[String]) -> Result<(), Error> {
        for index in 0..self.dirs.len() {
            match self.dirs.get(index).and_then(|dir| dir.parent) {
                Some(parent) => {
                    if let Some(parent) = self.dirs.get_mut(parent) {
                        parent.dirs.push(index);
                    }
                }
                None => self.root_dirs.push(index),
            }
        }
        for (name, _) in self.root_names() {
            if reserved.iter().any(|own| own.eq_ignore_ascii_case(&name)) {
                return Err(invalid_input(format!("{name:?} is a name the root keeps for itself")));
            }
        }
        // ISO 9660 names, unique in each directory (the root's beside the reserved ones).
        let mut taken: BTreeSet<String> = reserved.iter().cloned().collect();
        let (root_dirs, root_files) = (self.root_dirs.clone(), self.root_files.clone());
        self.name_children(&root_dirs, &root_files, &mut taken);
        for index in 0..self.dirs.len() {
            let Some((dirs, files)) = self.dirs.get(index).map(|dir| (dir.dirs.clone(), dir.files.clone())) else {
                continue;
            };
            self.name_children(&dirs, &files, &mut BTreeSet::new());
        }
        // Sizes that depend on the names only.
        for index in 0..self.dirs.len() {
            let fids_len = desc::file_identifier_descriptors(0, &self.dir_fids(index, 0))?.len();
            let iso_size = iso9660::directory_records((0, 0), (0, 0), &self.dir_iso_entries(index, 0), [0; 7]).len();
            if let Some(dir) = self.dirs.get_mut(index) {
                dir.fids_len = fids_len;
                dir.iso_size = iso_size as u64;
            }
        }
        Ok(())
    }

    fn name_children(&mut self, dirs: &[usize], files: &[usize], taken: &mut BTreeSet<String>) {
        let mut dirs = dirs.to_vec();
        dirs.sort_by(|a, b| self.dir_name(*a).cmp(self.dir_name(*b)));
        for index in dirs {
            let name = unique_iso_name(&iso9660::level1_dir_name(self.dir_name(index)), taken);
            taken.insert(name.clone());
            if let Some(dir) = self.dirs.get_mut(index) {
                dir.iso_name = name;
            }
        }
        let mut files = files.to_vec();
        files.sort_by(|a, b| self.file_name(*a).cmp(self.file_name(*b)));
        for index in files {
            let name = unique_iso_name(&iso9660::level1_file_name(self.file_name(index)), taken);
            taken.insert(name.clone());
            if let Some(file) = self.files.get_mut(index) {
                file.iso_name = name;
            }
        }
    }

    fn dir_name(&self, index: usize) -> &str {
        self.dirs.get(index).map_or("", |dir| dir.name.as_str())
    }

    fn file_name(&self, index: usize) -> &str {
        self.files.get(index).map_or("", |file| file.name.as_str())
    }

    /// The root's own entries of the content: name and whether it is a directory.
    fn root_names(&self) -> Vec<(String, bool)> {
        let dirs = self.root_dirs.iter().map(|index| (self.dir_name(*index).to_string(), true));
        let files = self.root_files.iter().map(|index| (self.file_name(*index).to_string(), false));
        dirs.chain(files).collect()
    }

    /// The number of directories at the root (each adds a link to the root directory).
    pub(crate) fn root_dir_count(&self) -> usize {
        self.root_dirs.len()
    }

    /// Places everything from partition block `start`: the directories (entry, identifiers, ISO
    /// 9660 directory), `extra` blocks for the caller (returned first: a moved root directory or
    /// path tables), the files' entries, the files' data. Unique IDs count from `unique`. Returns the
    /// caller's block, the block after the content and the next unique ID.
    pub(crate) fn layout(&mut self, start: u32, extra: u32, unique: u64) -> Result<(u32, u32, u64), Error> {
        let mut lbn = start;
        let mut unique = unique;
        let mut next_unique = || {
            let id = unique;
            unique = unique.saturating_add(1);
            id
        };
        for dir in &mut self.dirs {
            dir.unique_id = next_unique();
            dir.fe_lbn = lbn;
            lbn = add_u32(lbn, 1)?;
            dir.fids_lbn = lbn;
            lbn = add_u32(lbn, sectors_for(dir.fids_len as u64)?)?;
            dir.iso_lbn = lbn;
            lbn = add_u32(lbn, sectors_for(dir.iso_size)?)?;
        }
        let extra_lbn = lbn;
        lbn = add_u32(lbn, extra)?;
        for file in &mut self.files {
            file.unique_id = next_unique();
            file.fe_lbn = lbn;
            lbn = add_u32(lbn, 1)?;
        }
        for file in &mut self.files {
            file.data_lbn = lbn;
            lbn = add_u32(lbn, sectors_for(file.size)?.max(1))?;
        }
        Ok((extra_lbn, lbn, unique))
    }

    /// The root directory's file identifiers of the content.
    pub(crate) fn root_fids(&self) -> Vec<Fid> {
        self.child_fids(&self.root_dirs, &self.root_files)
    }

    /// The root's ISO 9660 directory records of the content.
    pub(crate) fn root_iso_entries(&self, partition_start: u32) -> Vec<DirEntry> {
        self.child_iso_entries(&self.root_dirs, &self.root_files, partition_start)
    }

    fn child_fids(&self, dirs: &[usize], files: &[usize]) -> Vec<Fid> {
        let mut fids: Vec<Fid> = dirs
            .iter()
            .filter_map(|index| self.dirs.get(*index))
            .map(|dir| Fid { name: Some(dir.name.clone()), is_dir: true, icb_lbn: dir.fe_lbn })
            .chain(files.iter().filter_map(|index| self.files.get(*index)).map(|file| Fid {
                name: Some(file.name.clone()),
                is_dir: false,
                icb_lbn: file.fe_lbn,
            }))
            .collect();
        fids.sort_by(|a, b| a.name.cmp(&b.name));
        fids
    }

    fn child_iso_entries(&self, dirs: &[usize], files: &[usize], partition_start: u32) -> Vec<DirEntry> {
        let dirs = dirs.iter().filter_map(|index| self.dirs.get(*index)).map(|dir| DirEntry {
            name: dir.iso_name.clone(),
            extent: partition_start.saturating_add(dir.iso_lbn),
            size: dir.iso_size,
            is_dir: true,
        });
        let files = files.iter().filter_map(|index| self.files.get(*index)).map(|file| DirEntry {
            name: file.iso_name.clone(),
            extent: partition_start.saturating_add(file.data_lbn),
            size: file.size,
            is_dir: false,
        });
        dirs.chain(files).collect()
    }

    /// Directory `index`'s file identifiers: its parent (`parent_fe`) and its entries.
    fn dir_fids(&self, index: usize, parent_fe: u32) -> Vec<Fid> {
        let mut fids = vec![Fid { name: None, is_dir: true, icb_lbn: parent_fe }];
        if let Some(dir) = self.dirs.get(index) {
            fids.extend(self.child_fids(&dir.dirs, &dir.files));
        }
        fids
    }

    fn dir_iso_entries(&self, index: usize, partition_start: u32) -> Vec<DirEntry> {
        self.dirs.get(index).map_or_else(Vec::new, |dir| self.child_iso_entries(&dir.dirs, &dir.files, partition_start))
    }

    /// The path table's records: the root (number 1), then every level's directories by parent
    /// number then name (ECMA-119 6.9.1), each with the number of its parent. `own` are the root's
    /// directories that are not content (the first directory), by ISO 9660 name and sector.
    pub(crate) fn path_entries(&self, root_extent: u32, own: &[(String, u32)], partition_start: u32) -> Vec<PathEntry> {
        let mut entries = vec![PathEntry { name: vec![0_u8], extent: root_extent, parent: 1 }];
        let mut level: Vec<(String, u32, Option<usize>, u16)> = own.iter().map(|(name, sector)| (name.clone(), *sector, None, 1_u16)).collect();
        level.extend(self.root_dirs.iter().filter_map(|index| {
            let dir = self.dirs.get(*index)?;
            Some((dir.iso_name.clone(), partition_start.saturating_add(dir.iso_lbn), Some(*index), 1_u16))
        }));
        while !level.is_empty() {
            level.sort_by(|a, b| (a.3, &a.0).cmp(&(b.3, &b.0)));
            let mut next = Vec::new();
            for (name, extent, index, parent) in level {
                entries.push(PathEntry { name: name.into_bytes(), extent, parent });
                let number = u16::try_from(entries.len()).unwrap_or(u16::MAX);
                let children = index.and_then(|index| self.dirs.get(index)).map_or(&[][..], |dir| dir.dirs.as_slice());
                for child in children {
                    if let Some(dir) = self.dirs.get(*child) {
                        next.push((dir.iso_name.clone(), partition_start.saturating_add(dir.iso_lbn), Some(*child), number));
                    }
                }
            }
            level = next;
        }
        entries
    }

    /// Everything of the content but the files' data, as (partition block, bytes), in block order:
    /// each directory's file entry, file identifiers and ISO 9660 directory, then each file's entry.
    pub(crate) fn metadata(&self, root: RootRefs, imp: &str, max_extent: u64) -> Result<Vec<(u32, Vec<u8>)>, Error> {
        let mut out = Vec::new();
        for (index, dir) in self.dirs.iter().enumerate() {
            let parent = dir.parent.and_then(|parent| self.dirs.get(parent));
            let parent_fe = parent.map_or(root.root_fe_lbn, |parent| parent.fe_lbn);
            let parent_iso = parent.map_or(root.root_iso, |parent| (root.partition_start.saturating_add(parent.iso_lbn), parent.iso_size));
            let fids = desc::file_identifier_descriptors(dir.fids_lbn, &self.dir_fids(index, parent_fe))?;
            let fids_len = u32::try_from(fids.len()).map_err(|_| invalid_input("a directory has too many entries"))?;
            // Its entry in its parent and the parent identifier of each of its directories (ECMA-167 4/14.9.6).
            let links = u16::try_from(dir.dirs.len().saturating_add(1)).unwrap_or(u16::MAX);
            let info =
                EntryInfo { is_dir: true, info_len: u64::from(fids_len), unique_id: dir.unique_id, link_count: links, unix_time: root.unix_time };
            out.push((dir.fe_lbn, desc::file_entry(dir.fe_lbn, info, &[Extent { lbn: dir.fids_lbn, len: fids_len }], imp)?));
            out.push((dir.fids_lbn, fids));
            let this = (root.partition_start.saturating_add(dir.iso_lbn), dir.iso_size);
            out.push((dir.iso_lbn, iso9660::directory_records(this, parent_iso, &self.dir_iso_entries(index, root.partition_start), root.date)));
        }
        for file in &self.files {
            let info = EntryInfo { is_dir: false, info_len: file.size, unique_id: file.unique_id, link_count: 1, unix_time: root.unix_time };
            out.push((file.fe_lbn, desc::file_entry(file.fe_lbn, info, &file_extents(file.data_lbn, file.size, max_extent)?, imp)?));
        }
        out.sort_by_key(|(lbn, _)| *lbn);
        Ok(out)
    }
}

/// The allocation descriptors of `size` bytes from block `lbn`: one for every `max_extent` bytes
/// (a whole number of blocks, at most [`desc::MAX_EXTENT_BYTES`]); an empty file has none.
pub(crate) fn file_extents(lbn: u32, size: u64, max_extent: u64) -> Result<Vec<Extent>, Error> {
    let mut extents = Vec::new();
    let mut lbn = lbn;
    let mut left = size;
    while left > 0 {
        let len = left.min(max_extent);
        extents.push(Extent { lbn, len: u32::try_from(len).map_err(|_| invalid_input("an extent is too large"))? });
        lbn = add_u32(lbn, sectors_for(len)?)?;
        left -= len;
    }
    Ok(extents)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_of_4_gib_minus_one_byte_fits_and_4_gib_does_not() {
        assert!(check_size(u64::from(u32::MAX), "a").is_ok());
        assert!(check_size(u64::from(u32::MAX) + 1, "a").is_err());
        // Its UDF extents fit a file entry, each with a length of 30 bits.
        let extents = file_extents(0, u64::from(u32::MAX), desc::MAX_EXTENT_BYTES).unwrap();
        assert!((1..=desc::MAX_SHORT_ADS).contains(&extents.len()));
        assert_eq!(extents.iter().map(|e| u64::from(e.len)).sum::<u64>(), u64::from(u32::MAX));
    }
}
