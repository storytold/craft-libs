//! The UDF 2.50 image: the file system of Blu-ray discs. Its directories and file entries live in a
//! metadata partition (UDF 2.2.10), a file in the physical partition that is recorded twice (the
//! metadata file and its mirror), with every file's data after both copies.
//!
//! | Sectors | What |
//! |---|---|
//! | 16 to 18 | volume recognition sequence: `BEA01`, `NSR03`, `TEA01` |
//! | 32 to 37, 48 to 53 | main and reserve volume descriptor sequences |
//! | 64, 65 | logical volume integrity descriptor and its terminator |
//! | 256 | anchor volume descriptor pointer |
//! | 512 | the physical partition: the metadata file's and the mirror's extended file entries in its blocks 0 and 1, the metadata from block 32, its mirror after it, then the files' data |
//! | last | anchor volume descriptor pointer |
//!
//! In the metadata partition: the file set descriptor at block 0, a terminating descriptor, every
//! directory's extended file entry and file identifiers in breadth-first order, then every file's
//! extended file entry; padded to a multiple of 32 blocks, the allocation unit.

use crate::desc::{self, MAX_EXTENT_BYTES};
use crate::desc250::{self, EntryExtent, EntryParams, FidParams, LvdParams, LvidParams};
use crate::sink::Sink;
use crate::{Error, ImageFile, Report, SECTOR_SIZE, Source, WriteOptions, add_u32, content, invalid_input, sectors_for};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::io::Write;

const PARTITION_START: u32 = 512;
const MAIN_VDS_SECTOR: u32 = 32;
const RESERVE_VDS_SECTOR: u32 = 48;
const LVID_SECTOR: u32 = 64;
const ANCHOR_SECTOR: u32 = 256;
const VDS_EXTENT_BYTES: u32 = 6 * SECTOR_SIZE as u32;
/// The metadata partition's allocation unit, in blocks (UDF 2.2.10).
const METADATA_UNIT: u32 = 32;
/// Where the metadata starts in the physical partition: after the two metadata file entries, at the
/// first allocation unit.
const METADATA_START: u32 = 32;
/// The most allocation descriptors one file gets here.
const MAX_FILE_EXTENTS: usize = 100;
/// Partition reference numbers: the physical partition and the metadata partition.
const PHYSICAL: u16 = 0;
const METADATA: u16 = 1;

/// A node of the image's tree.
struct Node {
    is_dir: bool,
    parent: usize,
    /// Children by name.
    children: BTreeMap<String, usize>,
    unique_id: u64,
    source: Option<Source>,
    size: u64,
    /// The metadata block of its extended file entry.
    fe_block: u32,
    /// A directory's identifiers: first metadata block, length in bytes, blocks.
    fid_first_block: u32,
    fid_len: u32,
    fid_blocks: u32,
    /// A file's data blocks in the physical partition.
    data_blocks: u32,
    extents: Vec<EntryExtent>,
}

impl Node {
    fn new(parent: usize, is_dir: bool, source: Option<Source>, size: u64) -> Self {
        Node {
            is_dir,
            parent,
            children: BTreeMap::new(),
            unique_id: 0,
            source,
            size,
            fe_block: 0,
            fid_first_block: 0,
            fid_len: 0,
            fid_blocks: 0,
            data_blocks: 0,
            extents: Vec::new(),
        }
    }
}

struct Tree {
    /// The root at index 0.
    nodes: Vec<Node>,
    next_unique_id: u64,
}

impl Tree {
    fn node(&self, index: usize) -> Result<&Node, Error> {
        self.nodes.get(index).ok_or_else(|| invalid_input("the tree lost a node"))
    }

    fn node_mut(&mut self, index: usize) -> Result<&mut Node, Error> {
        self.nodes.get_mut(index).ok_or_else(|| invalid_input("the tree lost a node"))
    }
}

struct Plan {
    image_sectors: u32,
    partition_blocks: u32,
    /// The metadata partition's size in blocks, a multiple of [`METADATA_UNIT`].
    metadata_blocks: u32,
    /// The blocks the metadata uses before its padding.
    raw_metadata_blocks: u32,
    first_file_sector: u32,
    /// Directories breadth-first, then files in the same order.
    dirs: Vec<usize>,
    files: Vec<usize>,
}

/// Writes a UDF 2.50 image of `files` to `out`, with the directories of `empty_dirs` (paths such as
/// `BDMV/AUXDATA`) there too although no file is in them. Directories are made from the paths.
///
/// Names are kept as they are (Latin-1 in one byte a character, anything else in two). The files'
/// data follows the tree breadth-first, each directory's entries by name. `out` is written front to
/// back; pass a buffered writer.
///
/// # Errors
///
/// [`Error::InvalidInput`] for a path UDF cannot hold (an empty name, `.`, `..`, `\` or NUL, a name
/// longer than 254 Latin-1 or 127 other characters), the same path twice, a directory and a file
/// of one path, a file larger than 100 extents of nearly 1 GiB, or an image of more than 2^32
/// sectors. [`Error::Io`], [`Error::SourceChanged`] and [`Error::Cancelled`] while writing.
pub fn write_udf250<W: Write>(out: &mut W, files: &[ImageFile], empty_dirs: &[String], options: &WriteOptions) -> Result<Report, Error> {
    write(out, files, empty_dirs, options, MAX_EXTENT_BYTES)
}

/// [`write_udf250`] with extents of at most `max_extent` bytes.
pub(crate) fn write<W: Write>(
    out: &mut W,
    files: &[ImageFile],
    empty_dirs: &[String],
    options: &WriteOptions,
    max_extent: u64,
) -> Result<Report, Error> {
    let mut tree = build_tree(files)?;
    add_directories(&mut tree, empty_dirs)?;
    assign_unique_ids(&mut tree)?;
    let plan = plan_layout(&mut tree, max_extent)?;
    let mut sink = Sink::new(out, options);
    write_image(&mut sink, &tree, &plan, options)?;
    sink.flush()?;
    Ok(Report { sectors: plan.image_sectors, first_file_sector: plan.first_file_sector })
}

fn split_path(path: &str) -> Result<Vec<&str>, Error> {
    let components: Vec<&str> = path.split('/').collect();
    for component in &components {
        content::check_name(component, path)?;
    }
    Ok(components)
}

/// The child of `parent` named `name`, made as a directory when there is none; an error when it
/// is a file.
fn directory_child(tree: &mut Tree, parent: usize, name: &str) -> Result<usize, Error> {
    if let Some(&child) = tree.node(parent)?.children.get(name) {
        if !tree.node(child)?.is_dir {
            return Err(invalid_input(format!("{name:?} is both a directory and a file")));
        }
        return Ok(child);
    }
    let child = tree.nodes.len();
    tree.nodes.push(Node::new(parent, true, None, 0));
    tree.node_mut(parent)?.children.insert(name.to_string(), child);
    Ok(child)
}

fn build_tree(files: &[ImageFile]) -> Result<Tree, Error> {
    let mut tree = Tree { nodes: vec![Node::new(0, true, None, 0)], next_unique_id: 16 };
    let mut seen = HashSet::new();
    for file in files {
        let components = split_path(&file.path)?;
        if !seen.insert(components.join("/")) {
            return Err(invalid_input(format!("{:?} is there twice", file.path)));
        }
        let size = file.source.size()?;
        let Some((name, dirs)) = components.split_last() else {
            continue;
        };
        let mut parent = 0usize;
        for dir in dirs {
            parent = directory_child(&mut tree, parent, dir)?;
        }
        if tree.node(parent)?.children.contains_key(*name) {
            return Err(invalid_input(format!("{name:?} is both a directory and a file")));
        }
        let child = tree.nodes.len();
        tree.nodes.push(Node::new(parent, false, Some(file.source.clone()), size));
        tree.node_mut(parent)?.children.insert((*name).to_string(), child);
    }
    Ok(tree)
}

/// Adds the directories of `dirs` that the files' paths did not make.
fn add_directories(tree: &mut Tree, dirs: &[String]) -> Result<(), Error> {
    for dir in dirs {
        let mut parent = 0usize;
        for component in split_path(dir)? {
            parent = directory_child(tree, parent, component)?;
        }
    }
    Ok(())
}

/// The nodes breadth-first from the root, each directory's children by name.
fn breadth_first(tree: &Tree) -> Result<Vec<usize>, Error> {
    let mut order = Vec::with_capacity(tree.nodes.len());
    let mut queue = VecDeque::from([0usize]);
    while let Some(index) = queue.pop_front() {
        order.push(index);
        queue.extend(tree.node(index)?.children.values().copied());
    }
    Ok(order)
}

/// Unique IDs breadth-first from 16: 0 is the root's, 1 to 15 are reserved (UDF 3.2.1.1).
fn assign_unique_ids(tree: &mut Tree) -> Result<(), Error> {
    let mut next = 16u64;
    for index in breadth_first(tree)?.into_iter().skip(1) {
        tree.node_mut(index)?.unique_id = next;
        next = next.checked_add(1).ok_or_else(|| invalid_input("too many files"))?;
    }
    tree.next_unique_id = next;
    Ok(())
}

/// The length of a directory's identifiers: its parent's, then one for each child.
fn directory_fid_len(node: &Node) -> Result<u32, Error> {
    let mut total = desc::fid_len(None)?;
    for name in node.children.keys() {
        total = total.saturating_add(desc::fid_len(Some(name))?);
    }
    u32::try_from(total).map_err(|_| invalid_input("a directory has too many entries"))
}

/// A file's long allocation descriptors from physical block `start`, each at most `max_extent` bytes.
fn file_extents(size: u64, start: u32, max_extent: u64) -> Result<Vec<EntryExtent>, Error> {
    let mut extents = Vec::new();
    let mut offset = 0u64;
    let mut block = start;
    while offset < size {
        if extents.len() >= MAX_FILE_EXTENTS {
            return Err(invalid_input("a file needs more allocation descriptors than its file entry holds"));
        }
        let chunk = (size - offset).min(max_extent);
        let length = u32::try_from(chunk).map_err(|_| invalid_input("an extent is too large"))?;
        extents.push(EntryExtent::Long { block, length, partition: PHYSICAL });
        block = add_u32(block, sectors_for(chunk)?)?;
        offset += chunk;
    }
    Ok(extents)
}

fn plan_layout(tree: &mut Tree, max_extent: u64) -> Result<Plan, Error> {
    let order = breadth_first(tree)?;
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for index in order {
        if tree.node(index)?.is_dir {
            dirs.push(index);
        } else {
            files.push(index);
        }
    }
    // Metadata blocks 0 and 1: the file set descriptor and its terminator.
    let mut block = 2u32;
    for &index in &dirs {
        let node = tree.node_mut(index)?;
        let fid_len = directory_fid_len(node)?;
        node.fe_block = block;
        node.fid_first_block = add_u32(block, 1)?;
        node.fid_len = fid_len;
        node.fid_blocks = sectors_for(u64::from(fid_len))?;
        node.extents = vec![EntryExtent::Short { block: node.fid_first_block, length: fid_len }];
        block = add_u32(node.fid_first_block, node.fid_blocks)?;
    }
    for &index in &files {
        tree.node_mut(index)?.fe_block = block;
        block = add_u32(block, 1)?;
    }
    let raw_metadata_blocks = block;
    let metadata_blocks = raw_metadata_blocks.div_ceil(METADATA_UNIT).saturating_mul(METADATA_UNIT);
    // The metadata file and its mirror are one extent each, whose length has 30 bits: refused here,
    // before anything is written.
    if u64::from(metadata_blocks) * SECTOR_SIZE as u64 > u64::from(desc::MAX_AD_LENGTH) {
        return Err(invalid_input("too many files and directories for one metadata extent"));
    }
    let file_data_start = add_u32(add_u32(METADATA_START, metadata_blocks)?, metadata_blocks)?;
    let mut data_block = file_data_start;
    let mut total_file_blocks = 0u32;
    for &index in &files {
        let node = tree.node_mut(index)?;
        let blocks = sectors_for(node.size)?;
        node.extents = file_extents(node.size, data_block, max_extent)?;
        node.data_blocks = blocks;
        data_block = add_u32(data_block, blocks)?;
        total_file_blocks = add_u32(total_file_blocks, blocks)?;
    }
    let partition_blocks = data_block;
    let image_sectors = add_u32(add_u32(PARTITION_START, partition_blocks)?, 1)?;
    let first_file_sector = if total_file_blocks > 0 { add_u32(PARTITION_START, file_data_start)? } else { 0 };
    Ok(Plan { image_sectors, partition_blocks, metadata_blocks, raw_metadata_blocks, first_file_sector, dirs, files })
}

/// One volume descriptor sequence from `sector`: primary, implementation use, partition, logical
/// volume, unallocated space, terminating. Each volume descriptor has its own sequence number, the
/// same in both sequences: descriptors with one number must be identical (ECMA-167 3/8.4.1), and
/// the reserve sequence must be equivalent to the main one (3/8.4.2.2, 3/8.4.2.3).
fn write_vds<W: Write>(sink: &mut Sink<'_, W>, sector: u32, plan: &Plan, options: &WriteOptions) -> Result<(), Error> {
    let (label, imp) = (&options.label, options.implementation_id.as_str());
    let at = |n: u32| add_u32(sector, n);
    sink.at_sector(sector, &desc250::pvd(sector, 0, label, options.unix_time, imp))?;
    sink.at_sector(at(1)?, &desc250::iuvd(at(1)?, 1, label, imp))?;
    sink.at_sector(at(2)?, &desc250::pd(at(2)?, 2, PARTITION_START, plan.partition_blocks, imp))?;
    let lvd = LvdParams {
        location: at(3)?,
        vds_number: 3,
        label,
        fsd_block: 0,
        integrity: (LVID_SECTOR, 2 * SECTOR_SIZE as u32),
        metadata_file: 0,
        metadata_mirror: 1,
    };
    sink.at_sector(at(3)?, &desc250::lvd(&lvd, imp))?;
    sink.at_sector(at(4)?, &desc250::usd(at(4)?, 4))?;
    sink.at_sector(at(5)?, &desc::terminating_descriptor(at(5)?, 3))
}

fn write_image<W: Write>(sink: &mut Sink<'_, W>, tree: &Tree, plan: &Plan, options: &WriteOptions) -> Result<(), Error> {
    sink.at_sector(16, &desc::vrs_sector(b"BEA01"))?;
    sink.at_sector(17, &desc::vrs_sector(b"NSR03"))?;
    sink.at_sector(18, &desc::vrs_sector(b"TEA01"))?;
    write_vds(sink, MAIN_VDS_SECTOR, plan, options)?;
    write_vds(sink, RESERVE_VDS_SECTOR, plan, options)?;
    let lvid = LvidParams {
        location: LVID_SECTOR,
        unix_time: options.unix_time,
        next_unique_id: tree.next_unique_id,
        files: u32::try_from(plan.files.len()).map_err(|_| invalid_input("too many files"))?,
        dirs: u32::try_from(plan.dirs.len()).map_err(|_| invalid_input("too many directories"))?,
        physical_blocks: plan.partition_blocks,
        metadata_blocks: plan.metadata_blocks,
    };
    sink.at_sector(LVID_SECTOR, &desc250::lvid(&lvid, &options.implementation_id))?;
    sink.at_sector(LVID_SECTOR + 1, &desc::terminating_descriptor(LVID_SECTOR + 1, 3))?;
    let anchor = |at| desc::anchor(at, 3, (VDS_EXTENT_BYTES, MAIN_VDS_SECTOR), (VDS_EXTENT_BYTES, RESERVE_VDS_SECTOR));
    sink.at_sector(ANCHOR_SECTOR, &anchor(ANCHOR_SECTOR))?;
    sink.seek_sector(PARTITION_START)?;
    write_partition(sink, tree, plan, options)?;
    let last = plan.image_sectors - 1;
    if sink.sector() != u64::from(last) {
        return Err(invalid_input("the image's layout does not add up"));
    }
    sink.at_sector(last, &anchor(last))
}

/// The metadata file's or its mirror's extended file entry: file type 250 or 251, at physical block
/// `location`, the metadata at physical block `start`.
fn metadata_entry(location: u32, file_type: u8, start: u32, plan: &Plan, options: &WriteOptions) -> Result<Vec<u8>, Error> {
    let bytes = u32::try_from(u64::from(plan.metadata_blocks) * SECTOR_SIZE as u64).map_err(|_| invalid_input("the metadata is too large"))?;
    let extents = [EntryExtent::Short { block: start, length: bytes }];
    let params = EntryParams {
        location,
        file_type,
        icb_flags: 0,
        info_len: u64::from(bytes),
        logical_blocks: u64::from(plan.metadata_blocks),
        unique_id: u64::from(location) + 1,
        link_count: 1,
        unix_time: options.unix_time,
        extents: &extents,
    };
    desc250::file_entry(&params, &options.implementation_id)
}

fn write_partition<W: Write>(sink: &mut Sink<'_, W>, tree: &Tree, plan: &Plan, options: &WriteOptions) -> Result<(), Error> {
    let mirror_start = add_u32(METADATA_START, plan.metadata_blocks)?;
    sink.sectors(&metadata_entry(0, 250, METADATA_START, plan, options)?)?;
    sink.sectors(&metadata_entry(1, 251, mirror_start, plan, options)?)?;
    sink.seek_sector(add_u32(PARTITION_START, METADATA_START)?)?;
    write_metadata(sink, tree, plan, options)?;
    write_metadata(sink, tree, plan, options)?;
    for &index in &plan.files {
        let node = tree.node(index)?;
        if let Some(source) = &node.source {
            sink.copy(source, node.size)?;
        }
    }
    Ok(())
}

/// One copy of the metadata partition: the file set descriptor, its terminator, every directory
/// (entry and identifiers), every file's entry, then zeros to the end of the allocation unit.
fn write_metadata<W: Write>(sink: &mut Sink<'_, W>, tree: &Tree, plan: &Plan, options: &WriteOptions) -> Result<(), Error> {
    let start = sink.sector();
    let (unix_time, imp) = (options.unix_time, options.implementation_id.as_str());
    sink.sectors(&desc250::fsd(0, &options.label, tree.node(0)?.fe_block, unix_time))?;
    sink.sectors(&desc::terminating_descriptor(1, 3))?;
    for &index in &plan.dirs {
        let node = tree.node(index)?;
        let subdirs = node.children.values().filter(|&&child| tree.nodes.get(child).is_some_and(|c| c.is_dir)).count();
        let params = EntryParams {
            location: node.fe_block,
            file_type: 4,
            icb_flags: 0,
            info_len: u64::from(node.fid_len),
            logical_blocks: u64::from(node.fid_blocks),
            unique_id: node.unique_id,
            link_count: u16::try_from(subdirs + 1).map_err(|_| invalid_input("a directory has too many subdirectories"))?,
            unix_time,
            extents: &node.extents,
        };
        sink.sectors(&desc250::file_entry(&params, imp)?)?;
        let fids = directory_fids(node, tree)?;
        sink.sectors(&fids)?;
        let padding = u64::from(node.fid_blocks).saturating_sub(sectors_for(fids.len() as u64)?.into());
        sink.zeros(padding * SECTOR_SIZE as u64)?;
    }
    for &index in &plan.files {
        let node = tree.node(index)?;
        let params = EntryParams {
            location: node.fe_block,
            file_type: 5,
            icb_flags: 1,
            info_len: node.size,
            logical_blocks: u64::from(node.data_blocks),
            unique_id: node.unique_id,
            link_count: 1,
            unix_time,
            extents: &node.extents,
        };
        sink.sectors(&desc250::file_entry(&params, imp)?)?;
    }
    if sink.sector() - start != u64::from(plan.raw_metadata_blocks) {
        return Err(invalid_input("the metadata's layout does not add up"));
    }
    sink.zeros(u64::from(plan.metadata_blocks - plan.raw_metadata_blocks) * SECTOR_SIZE as u64)
}

/// A directory's identifiers: its parent, then its children by name. Each records the metadata
/// block that holds its first byte, and the low 32 bits of the named entry's unique ID.
fn directory_fids(node: &Node, tree: &Tree) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    let parent = tree.node(node.parent)?;
    let entries = std::iter::once((None, 0x0A, parent)).chain(
        node.children
            .iter()
            .filter_map(|(name, &child)| tree.nodes.get(child).map(|child| (Some(name.as_str()), if child.is_dir { 0x02 } else { 0x00 }, child))),
    );
    for (name, characteristics, target) in entries {
        let offset = u32::try_from(out.len() / SECTOR_SIZE).map_err(|_| invalid_input("a directory is too large"))?;
        out.extend(desc250::fid(&FidParams {
            location: add_u32(node.fid_first_block, offset)?,
            characteristics,
            name,
            icb_partition: METADATA,
            icb_block: target.fe_block,
            icb_unique_id: (target.unique_id & 0xFFFF_FFFF) as u32,
        })?);
    }
    if u32::try_from(out.len()).ok() != Some(node.fid_len) {
        return Err(invalid_input("a directory's size does not add up"));
    }
    Ok(out)
}
