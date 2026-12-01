//! The UDF 1.02 + ISO 9660 bridge image: both file systems describe the same files at the same
//! sectors. UDF 1.02 is what DVD players read; ISO 9660 is there for systems that read nothing else.
//!
//! The layout, in sectors:
//!
//! | Sectors | What |
//! |---|---|
//! | 0 to 15 | system area, zeros (ECMA-119 6.2.1) |
//! | 16, 17 | ISO 9660 primary volume descriptor and terminator |
//! | 18 to 20 | volume recognition sequence: `BEA01`, `NSR02`, `TEA01` (ECMA-167 2/8.3) |
//! | 32 to 37, 48 to 53 | main and reserve volume descriptor sequences (ECMA-167 3/8.4) |
//! | 64, 65 | logical volume integrity descriptor and its terminator |
//! | 256 | anchor volume descriptor pointer (ECMA-167 3/8.4.2.1) |
//! | 257, 258 | ISO 9660 path tables, type L and type M |
//! | 259 | ISO 9660 root directory |
//! | 260 | the first directory's ISO 9660 records (more sectors when they need them) |
//! | 261 or after them | the UDF partition: file set descriptor, the root's and the first directory's entries and identifiers, the first directory's file entries, its files' data, then the rest of the tree |
//! | last | anchor volume descriptor pointer |
//!
//! A root directory or path table longer than its one sector moves behind the rest of the tree, so
//! the first directory's files stay where they are however large the tree is.

use crate::content::{self, Content, RootRefs};
use crate::desc::{self, Counts, EntryInfo, Extent, Fid};
use crate::iso9660::{self, DirEntry, PvdParams};
use crate::sink::Sink;
use crate::{Error, ImageFile, Report, SECTOR_SIZE, Source, WriteOptions, add_u32, invalid_input, sectors_for, time};
use std::collections::BTreeSet;
use std::io::Write;

const PARTITION_START_BASE: u32 = 261;
const MAIN_VDS_SECTOR: u32 = 32;
const RESERVE_VDS_SECTOR: u32 = 48;
const LVID_SECTOR: u32 = 64;
const LVID_TD_SECTOR: u32 = 65;
const ANCHOR_SECTOR: u32 = 256;
/// Each volume descriptor sequence extent is 16 sectors (ECMA-167 3/8.4.2: at least 16).
const VDS_EXTENT_BYTES: u32 = 16 * SECTOR_SIZE as u32;
const LVID_EXTENT_BYTES: u32 = 2 * SECTOR_SIZE as u32;
/// Unique IDs (ECMA-167 4/14.9.11, UDF 3.2.1.1): 0 for the root, 1 to 15 reserved, 16 for the first
/// directory, then one for each file.
const FIRST_DIR_UNIQUE_ID: u64 = 16;
/// The largest file ISO 9660 describes in one directory record.
const MAX_FIRST_FILE_BYTES: u64 = u32::MAX as u64;

/// A directory in the root whose files come first on the disc, before anything else of the tree,
/// in the order given and without gaps between them other than those asked for. DVD-Video's
/// `VIDEO_TS` is one ([`crate::dvd::video_ts`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirstDir {
    /// The directory's name in the root.
    pub name: String,
    /// Its files, in the order their data is laid out.
    pub files: Vec<FirstDirFile>,
    /// Other names the root keeps for itself: the tree may use none of them or this directory's
    /// name, compared without regard to ASCII case.
    pub reserved_names: Vec<String>,
}

/// A file of the [`FirstDir`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirstDirFile {
    /// The file's name. Both file systems record it as an ISO 9660 level 1 name (eight and three
    /// upper-case letters, digits and `_`), the form DVD-Video uses; other characters become `_`.
    pub name: String,
    /// The file's bytes. At most 4 GiB minus one byte.
    pub source: Source,
    /// Unused sectors left before the file's data.
    pub gap_before: u32,
}

/// A file of the first directory as laid out.
struct FirstFile<'a> {
    /// The level 1 name, in both file systems.
    name: String,
    source: &'a Source,
    size: u64,
    gap_before: u32,
    fe_lbn: u32,
    data_lbn: u32,
}

/// The ISO 9660 sizes the layout depends on.
struct IsoSizes {
    root_size: u64,
    first_size: u64,
    partition_start: u32,
    path_table_size: u32,
}

impl IsoSizes {
    /// The sectors the root directory takes behind the tree when it is too long for its sector.
    fn moved_root_sectors(&self) -> Result<u32, Error> {
        if self.root_size > SECTOR_SIZE as u64 { sectors_for(self.root_size) } else { Ok(0) }
    }

    /// The sectors one path table takes behind the tree when it is too long for its sector.
    fn moved_path_sectors(&self) -> Result<u32, Error> {
        if u64::from(self.path_table_size) > SECTOR_SIZE as u64 { sectors_for(u64::from(self.path_table_size)) } else { Ok(0) }
    }
}

/// Where the UDF structures are, in partition blocks.
struct UdfLbns {
    fsd: u32,
    td: u32,
    root_fe: u32,
    root_fids: u32,
    first_fe: u32,
    first_fids: u32,
}

struct Plan {
    lbns: UdfLbns,
    partition_start: u32,
    partition_length: u32,
    total_sectors: u32,
    first_file_sector: u32,
    counts: Counts,
    /// The ISO 9660 root directory's sector, and the two path tables'.
    iso_root: u32,
    path_tables: (u32, u32),
}

/// The ISO 9660 sectors, built before anything is written.
struct IsoBytes {
    pvd: [u8; SECTOR_SIZE],
    path_l: Vec<u8>,
    path_m: Vec<u8>,
    root_dir: Vec<u8>,
    first_dir: Vec<u8>,
}

/// Everything the writer reads, borrowed.
struct Input<'a> {
    first: Option<&'a FirstDir>,
    first_files: Vec<FirstFile<'a>>,
    /// The first directory's ISO 9660 name.
    first_iso_name: String,
    content: Content,
    options: &'a WriteOptions,
    /// The longest extent of one allocation descriptor.
    max_extent: u64,
}

/// Writes a UDF 1.02 + ISO 9660 bridge image of `files`, with `first_dir`'s files first, to `out`.
///
/// Both file systems list the same files at the same sectors. UDF keeps the names as they are
/// (Latin-1 in one byte a character, anything else in two); ISO 9660 has level 1 names (eight and
/// three upper-case letters, digits and `_`), made unique in each directory with a number where
/// two would be the same. `out` is written front to back; pass a buffered writer.
///
/// # Errors
///
/// [`Error::InvalidInput`] for a tree the two file systems cannot hold: a name UDF cannot hold
/// (empty, `.`, `..`, with `\` or NUL, longer than 254 Latin-1 or 127 other characters), a path
/// more than seven directories deep (ISO 9660), a file of 4 GiB or more, the same path twice, a
/// directory and a file of one path, a reserved name in the root, two first-directory files with
/// the same level 1 name. [`Error::Io`], [`Error::SourceChanged`] and [`Error::Cancelled`] while
/// writing.
pub fn write_bridge<W: Write>(out: &mut W, first_dir: Option<&FirstDir>, files: &[ImageFile], options: &WriteOptions) -> Result<Report, Error> {
    write(out, first_dir, files, options, desc::MAX_EXTENT_BYTES)
}

/// [`write_bridge`] with extents of at most `max_extent` bytes.
pub(crate) fn write<W: Write>(
    out: &mut W,
    first_dir: Option<&FirstDir>,
    files: &[ImageFile],
    options: &WriteOptions,
    max_extent: u64,
) -> Result<Report, Error> {
    let first_files = prepare_first(first_dir)?;
    let first_iso_name = first_dir.map(|dir| iso9660::level1_dir_name(&dir.name)).unwrap_or_default();
    let mut reserved = Vec::new();
    if let Some(dir) = first_dir {
        reserved.push(dir.name.clone());
        reserved.push(first_iso_name.clone());
        reserved.extend(dir.reserved_names.iter().cloned());
    }
    reserved.dedup();
    let content = Content::build(files, &reserved)?;
    let mut input = Input { first: first_dir, first_files, first_iso_name, content, options, max_extent };
    let date = time::iso_record_date(options.unix_time);

    let iso_sizes = compute_iso_sizes(&input, date)?;
    let plan = allocate_plan(&iso_sizes, &mut input)?;
    let iso = build_iso_bytes(&input, &plan, &iso_sizes, date)?;

    let mut sink = Sink::new(out, options);
    write_head(&mut sink, &iso, &plan, options)?;
    write_iso_fixed(&mut sink, &iso, &plan)?;
    write_udf(&mut sink, &plan, &input)?;
    for file in &input.first_files {
        sink.seek_sector(add_u32(plan.partition_start, file.data_lbn)?)?;
        sink.copy(file.source, file.size)?;
    }
    let refs = RootRefs {
        partition_start: plan.partition_start,
        root_fe_lbn: plan.lbns.root_fe,
        root_iso: (plan.iso_root, iso_sizes.root_size),
        date,
        unix_time: options.unix_time,
    };
    write_content(&mut sink, &input, refs, (&plan, &iso))?;
    let last = plan.total_sectors.checked_sub(1).ok_or_else(|| invalid_input("empty image"))?;
    let anchor = desc::anchor(last, 2, (VDS_EXTENT_BYTES, MAIN_VDS_SECTOR), (VDS_EXTENT_BYTES, RESERVE_VDS_SECTOR));
    sink.at_sector(last, &anchor)?;
    sink.flush()?;
    Ok(Report { sectors: plan.total_sectors, first_file_sector: plan.first_file_sector })
}

/// The first directory's files with their sizes and level 1 names, checked.
fn prepare_first(first_dir: Option<&FirstDir>) -> Result<Vec<FirstFile<'_>>, Error> {
    let Some(dir) = first_dir else {
        return Ok(Vec::new());
    };
    content::check_name(&dir.name, &dir.name)?;
    let mut names = BTreeSet::new();
    let mut out = Vec::with_capacity(dir.files.len());
    for file in &dir.files {
        let name = iso9660::level1_file_name(&file.name);
        if !names.insert(name.clone()) {
            return Err(invalid_input(format!("two files of {:?} are both named {name:?}", dir.name)));
        }
        let size = file.source.size()?;
        if size >= MAX_FIRST_FILE_BYTES {
            return Err(invalid_input(format!("{:?} is 4 GiB or more, too large for ISO 9660", file.name)));
        }
        out.push(FirstFile { name, source: &file.source, size, gap_before: file.gap_before, fe_lbn: 0, data_lbn: 0 });
    }
    Ok(out)
}

/// The first directory's ISO 9660 records as they will be, at `partition_start`.
fn first_iso_entries(input: &Input<'_>, partition_start: u32) -> Vec<DirEntry> {
    input
        .first_files
        .iter()
        .map(|file| DirEntry { name: file.name.clone(), extent: partition_start.saturating_add(file.data_lbn), size: file.size, is_dir: false })
        .collect()
}

/// The root's ISO 9660 records: the first directory, then the tree's.
fn root_iso_entries(input: &Input<'_>, first_size: u64, partition_start: u32) -> Vec<DirEntry> {
    let mut entries = Vec::new();
    if input.first.is_some() {
        entries.push(DirEntry { name: input.first_iso_name.clone(), extent: iso9660::FIRST_DIR_SECTOR, size: first_size, is_dir: true });
    }
    entries.extend(input.content.root_iso_entries(partition_start));
    entries
}

fn own_dirs(input: &Input<'_>) -> Vec<(String, u32)> {
    if input.first.is_some() { vec![(input.first_iso_name.clone(), iso9660::FIRST_DIR_SECTOR)] } else { Vec::new() }
}

fn compute_iso_sizes(input: &Input<'_>, date: [u8; 7]) -> Result<IsoSizes, Error> {
    let first_size = if input.first.is_some() {
        let records = iso9660::directory_records((iso9660::FIRST_DIR_SECTOR, 0), (iso9660::ROOT_DIR_SECTOR, 0), &first_iso_entries(input, 0), date);
        records.len() as u64
    } else {
        0
    };
    let root_entries = root_iso_entries(input, first_size, 0);
    let root_size = iso9660::directory_records((iso9660::ROOT_DIR_SECTOR, 0), (iso9660::ROOT_DIR_SECTOR, 0), &root_entries, date).len() as u64;
    let after_first = add_u32(iso9660::FIRST_DIR_SECTOR, sectors_for(first_size)?)?;
    let partition_start = after_first.max(PARTITION_START_BASE);
    let path_entries = input.content.path_entries(iso9660::ROOT_DIR_SECTOR, &own_dirs(input), 0);
    let path_table_size = u32::try_from(iso9660::path_table(&path_entries, false).len()).map_err(|_| invalid_input("the path table is too large"))?;
    Ok(IsoSizes { root_size, first_size, partition_start, path_table_size })
}

/// The root's file identifiers: its parent (itself), the first directory, then the tree's.
fn root_fids(input: &Input<'_>, root_fe: u32, first_fe: u32) -> Vec<Fid> {
    let mut fids = vec![Fid { name: None, is_dir: true, icb_lbn: root_fe }];
    if let Some(dir) = input.first {
        fids.push(Fid { name: Some(dir.name.clone()), is_dir: true, icb_lbn: first_fe });
    }
    fids.extend(input.content.root_fids());
    fids
}

/// The first directory's file identifiers: its parent (the root), then its files by name.
fn first_fids(input: &Input<'_>, root_fe: u32) -> Vec<Fid> {
    let mut files: Vec<&FirstFile<'_>> = input.first_files.iter().collect();
    files.sort_by(|a, b| a.name.cmp(&b.name));
    let mut fids = vec![Fid { name: None, is_dir: true, icb_lbn: root_fe }];
    fids.extend(files.into_iter().map(|file| Fid { name: Some(file.name.clone()), is_dir: false, icb_lbn: file.fe_lbn }));
    fids
}

fn allocate_plan(iso_sizes: &IsoSizes, input: &mut Input<'_>) -> Result<Plan, Error> {
    let partition_start = iso_sizes.partition_start;
    let root_fids_sectors = sectors_for(desc::file_identifier_descriptors(0, &root_fids(input, 0, 0))?.len() as u64)?;
    let first_fids_sectors =
        if input.first.is_some() { sectors_for(desc::file_identifier_descriptors(0, &first_fids(input, 0))?.len() as u64)? } else { 0 };

    let fsd = 0;
    let td = 1;
    let root_fe = 2;
    let root_fids_lbn = 3;
    let mut lbn = add_u32(root_fids_lbn, root_fids_sectors)?;
    let (first_fe, first_fids_lbn) = if input.first.is_some() {
        let fe = lbn;
        lbn = add_u32(lbn, 1)?;
        let fids = lbn;
        lbn = add_u32(lbn, first_fids_sectors)?;
        (fe, fids)
    } else {
        (0, 0)
    };
    for file in &mut input.first_files {
        file.fe_lbn = lbn;
        lbn = add_u32(lbn, 1)?;
    }
    let file_data = lbn;
    let mut data_lbn = file_data;
    for file in &mut input.first_files {
        data_lbn = add_u32(data_lbn, file.gap_before)?;
        file.data_lbn = data_lbn;
        data_lbn = add_u32(data_lbn, sectors_for(file.size)?.max(1))?;
    }
    let first_count = input.first_files.len() as u64;
    let content_unique = if input.first.is_some() { FIRST_DIR_UNIQUE_ID + 1 + first_count } else { FIRST_DIR_UNIQUE_ID };
    // The tree after the first directory's files, with the ISO 9660 root directory and path tables
    // among it when they are too long for their sectors.
    let (moved_root, moved_path) = (iso_sizes.moved_root_sectors()?, iso_sizes.moved_path_sectors()?);
    let extra = add_u32(moved_path.checked_mul(2).ok_or_else(|| invalid_input("the path table is too large"))?, moved_root)?;
    let (extra_lbn, partition_length, next_unique_id) = input.content.layout(data_lbn, extra, content_unique)?;
    let extra_sector = add_u32(partition_start, extra_lbn)?;
    let iso_root = if moved_root > 0 { extra_sector } else { iso9660::ROOT_DIR_SECTOR };
    let path_tables = if moved_path > 0 {
        let l = add_u32(extra_sector, moved_root)?;
        (l, add_u32(l, moved_path)?)
    } else {
        (iso9660::PATH_TABLE_L_SECTOR, iso9660::PATH_TABLE_M_SECTOR)
    };
    let total_sectors = add_u32(add_u32(partition_start, partition_length)?, 1)?;
    let files = input.first_files.len().saturating_add(input.content.files.len());
    let dirs = input.content.dirs.len() + 1 + usize::from(input.first.is_some());
    let counts = Counts {
        next_unique_id,
        files: u32::try_from(files).map_err(|_| invalid_input("too many files"))?,
        dirs: u32::try_from(dirs).map_err(|_| invalid_input("too many directories"))?,
    };
    Ok(Plan {
        lbns: UdfLbns { fsd, td, root_fe, root_fids: root_fids_lbn, first_fe, first_fids: first_fids_lbn },
        partition_start,
        partition_length,
        total_sectors,
        first_file_sector: add_u32(partition_start, file_data)?,
        counts,
        iso_root,
        path_tables,
    })
}

fn build_iso_bytes(input: &Input<'_>, plan: &Plan, sizes: &IsoSizes, date: [u8; 7]) -> Result<IsoBytes, Error> {
    let root = (plan.iso_root, sizes.root_size);
    let root_dir = iso9660::directory_records(root, root, &root_iso_entries(input, sizes.first_size, plan.partition_start), date);
    let first_dir = if input.first.is_some() {
        iso9660::directory_records((iso9660::FIRST_DIR_SECTOR, sizes.first_size), root, &first_iso_entries(input, plan.partition_start), date)
    } else {
        Vec::new()
    };
    let path_entries = input.content.path_entries(plan.iso_root, &own_dirs(input), plan.partition_start);
    let options = input.options;
    let volume_id = iso9660::d_characters(options.iso_label.as_deref().unwrap_or(&options.label), 32);
    let application_id = options.implementation_id.trim_start_matches('*');
    let params = PvdParams {
        volume_id: &volume_id,
        application_id,
        volume_space_size: plan.total_sectors,
        path_table_size: sizes.path_table_size,
        path_tables: plan.path_tables,
        root_extent: plan.iso_root,
        root_size: sizes.root_size,
        unix_time: options.unix_time,
    };
    Ok(IsoBytes {
        pvd: iso9660::pvd(&params),
        path_l: iso9660::path_table(&path_entries, false),
        path_m: iso9660::path_table(&path_entries, true),
        root_dir,
        first_dir,
    })
}

/// Sectors 0 to 256: the ISO 9660 volume descriptors, the volume recognition sequence, both volume
/// descriptor sequences, the integrity sequence and the first anchor.
fn write_head<W: Write>(sink: &mut Sink<'_, W>, iso: &IsoBytes, plan: &Plan, options: &WriteOptions) -> Result<(), Error> {
    sink.at_sector(iso9660::PVD_SECTOR, &iso.pvd)?;
    sink.at_sector(iso9660::TERMINATOR_SECTOR, &iso9660::terminator())?;
    sink.at_sector(18, &desc::vrs_sector(b"BEA01"))?;
    sink.at_sector(19, &desc::vrs_sector(b"NSR02"))?;
    sink.at_sector(20, &desc::vrs_sector(b"TEA01"))?;
    write_vds(sink, MAIN_VDS_SECTOR, plan, options)?;
    write_vds(sink, RESERVE_VDS_SECTOR, plan, options)?;
    let imp = &options.implementation_id;
    let lvid = desc::logical_volume_integrity(LVID_SECTOR, options.unix_time, plan.counts, plan.partition_length, imp);
    sink.at_sector(LVID_SECTOR, &lvid)?;
    sink.at_sector(LVID_TD_SECTOR, &desc::terminating_descriptor(LVID_TD_SECTOR, 2))?;
    let anchor = desc::anchor(ANCHOR_SECTOR, 2, (VDS_EXTENT_BYTES, MAIN_VDS_SECTOR), (VDS_EXTENT_BYTES, RESERVE_VDS_SECTOR));
    sink.at_sector(ANCHOR_SECTOR, &anchor)
}

/// One volume descriptor sequence from `start`: primary, implementation use, partition, logical
/// volume, unallocated space, terminating.
fn write_vds<W: Write>(sink: &mut Sink<'_, W>, start: u32, plan: &Plan, options: &WriteOptions) -> Result<(), Error> {
    let (label, unix_time, imp) = (&options.label, options.unix_time, &options.implementation_id);
    sink.at_sector(start, &desc::primary_volume_descriptor(start, label, &volume_set_id(label, unix_time), unix_time, imp))?;
    let at = |n: u32| add_u32(start, n);
    sink.at_sector(at(1)?, &desc::implementation_use_volume_descriptor(at(1)?, label, imp))?;
    sink.at_sector(at(2)?, &desc::partition_descriptor(at(2)?, plan.partition_start, plan.partition_length, imp))?;
    sink.at_sector(at(3)?, &desc::logical_volume_descriptor(at(3)?, label, plan.lbns.fsd, (LVID_EXTENT_BYTES, LVID_SECTOR), imp))?;
    sink.at_sector(at(4)?, &desc::unallocated_space_descriptor(at(4)?))?;
    sink.at_sector(at(5)?, &desc::terminating_descriptor(at(5)?, 2))
}

/// The ISO 9660 structures at their fixed sectors (those too long for them come later).
fn write_iso_fixed<W: Write>(sink: &mut Sink<'_, W>, iso: &IsoBytes, plan: &Plan) -> Result<(), Error> {
    if plan.path_tables.0 == iso9660::PATH_TABLE_L_SECTOR {
        sink.at_sector(iso9660::PATH_TABLE_L_SECTOR, &iso.path_l)?;
        sink.at_sector(iso9660::PATH_TABLE_M_SECTOR, &iso.path_m)?;
    }
    if plan.iso_root == iso9660::ROOT_DIR_SECTOR {
        sink.at_sector(iso9660::ROOT_DIR_SECTOR, &iso.root_dir)?;
    }
    if !iso.first_dir.is_empty() {
        sink.at_sector(iso9660::FIRST_DIR_SECTOR, &iso.first_dir)?;
    }
    Ok(())
}

/// The start of the partition: the file set descriptor, the root's and the first directory's file
/// entries and identifiers, and the first directory's files' entries. Descriptors in the partition
/// record their logical block in it as their tag location (ECMA-167 4/7.2.1), not the sector.
fn write_udf<W: Write>(sink: &mut Sink<'_, W>, plan: &Plan, input: &Input<'_>) -> Result<(), Error> {
    let options = input.options;
    let (unix_time, imp) = (options.unix_time, options.implementation_id.as_str());
    let lbns = &plan.lbns;
    let sector = |lbn: u32| add_u32(plan.partition_start, lbn);
    sink.at_sector(sector(lbns.fsd)?, &desc::file_set_descriptor(lbns.fsd, unix_time, &options.label, lbns.root_fe))?;
    sink.at_sector(sector(lbns.td)?, &desc::terminating_descriptor(lbns.td, 2))?;

    let root_fids = desc::file_identifier_descriptors(lbns.root_fids, &root_fids(input, lbns.root_fe, lbns.first_fe))?;
    // The root is named by its own parent identifier and by each subdirectory's (ECMA-167 4/14.9.6).
    let root_links = 1 + usize::from(input.first.is_some()) + input.content.root_dir_count();
    let root_fe = directory_entry(lbns.root_fe, lbns.root_fids, root_fids.len(), (0, root_links), unix_time, imp)?;
    sink.at_sector(sector(lbns.root_fe)?, &root_fe)?;
    sink.at_sector(sector(lbns.root_fids)?, &root_fids)?;

    if input.first.is_some() {
        let fids = desc::file_identifier_descriptors(lbns.first_fids, &first_fids(input, lbns.root_fe))?;
        let fe = directory_entry(lbns.first_fe, lbns.first_fids, fids.len(), (FIRST_DIR_UNIQUE_ID, 1), unix_time, imp)?;
        sink.at_sector(sector(lbns.first_fe)?, &fe)?;
        sink.at_sector(sector(lbns.first_fids)?, &fids)?;
    }
    for (unique_id, file) in (FIRST_DIR_UNIQUE_ID + 1..).zip(&input.first_files) {
        // An empty file keeps its sector (both file systems point at it), so its extent covers it.
        let extents = if file.size == 0 {
            vec![Extent { lbn: file.data_lbn, len: SECTOR_SIZE as u32 }]
        } else {
            content::file_extents(file.data_lbn, file.size, input.max_extent)?
        };
        let info = EntryInfo { is_dir: false, info_len: file.size, unique_id, link_count: 1, unix_time };
        sink.at_sector(sector(file.fe_lbn)?, &desc::file_entry(file.fe_lbn, info, &extents, imp)?)?;
    }
    Ok(())
}

/// A directory's file entry: its identifiers at `fids_lbn`, `(unique ID, link count)`. Its
/// information length is the size of its identifiers (ECMA-167 4/14.9.10).
fn directory_entry(lbn: u32, fids_lbn: u32, fids_len: usize, (unique_id, links): (u64, usize), unix_time: i64, imp: &str) -> Result<Vec<u8>, Error> {
    let len = u32::try_from(fids_len).map_err(|_| invalid_input("a directory has too many entries"))?;
    let link_count = u16::try_from(links).unwrap_or(u16::MAX);
    let info = EntryInfo { is_dir: true, info_len: u64::from(len), unique_id, link_count, unix_time };
    desc::file_entry(lbn, info, &[Extent { lbn: fids_lbn, len }], imp)
}

/// The tree after the first directory's files: its directories' entries and records, a moved ISO
/// 9660 root directory and path tables, its files' entries, then its files' data.
fn write_content<W: Write>(sink: &mut Sink<'_, W>, input: &Input<'_>, refs: RootRefs, (plan, iso): (&Plan, &IsoBytes)) -> Result<(), Error> {
    let metadata = input.content.metadata(refs, &input.options.implementation_id, input.max_extent)?;
    let mut pieces: Vec<(u32, &[u8])> = Vec::new();
    for (lbn, data) in &metadata {
        pieces.push((add_u32(plan.partition_start, *lbn)?, data.as_slice()));
    }
    if plan.iso_root != iso9660::ROOT_DIR_SECTOR {
        pieces.push((plan.iso_root, iso.root_dir.as_slice()));
    }
    if plan.path_tables.0 != iso9660::PATH_TABLE_L_SECTOR {
        pieces.push((plan.path_tables.0, iso.path_l.as_slice()));
        pieces.push((plan.path_tables.1, iso.path_m.as_slice()));
    }
    pieces.sort_by_key(|(sector, _)| *sector);
    for (sector, data) in pieces {
        sink.at_sector(sector, data)?;
    }
    for file in &input.content.files {
        sink.seek_sector(add_u32(plan.partition_start, file.data_lbn)?)?;
        sink.copy(&file.source, file.size)?;
    }
    Ok(())
}

/// The volume set identifier (UDF 2.2.2.5): unique in its first 16 characters, the first 8 of them
/// the hexadecimal digits of the recording time, then the volume's name.
fn volume_set_id(label: &str, unix_time: i64) -> String {
    let stamp = u32::try_from(unix_time.rem_euclid(1 << 32)).unwrap_or(0);
    format!("{stamp:08x}{:8}{label}", "")
}
