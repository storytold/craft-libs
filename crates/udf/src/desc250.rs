//! The UDF 2.50 (NSR03) descriptors: descriptor version 3, the metadata partition map (UDF 2.2.10)
//! and extended file entries (ECMA-167 4/14.17).

use crate::desc::{
    DOMAIN_ID, dstring, finish_tag, put_bytes, put_charspec_cs0_at, put_entity_at, put_extent_ad_at, put_long_ad_at, put_u8, put_u16, put_u32,
    put_u64,
};
use crate::{Error, SECTOR_SIZE, invalid_input, time};

/// The size of an extended file entry before its allocation descriptors (ECMA-167 4/14.17).
const EFE_BASE: usize = 216;
/// The entity identifier suffix of a UDF 2.50 "UDF identifier" (UDF 2.1.5.3): the revision, 0x0250.
const SUFFIX_250: [u8; 8] = [0x50, 0x02, 0, 0, 0, 0, 0, 0];
/// The UDF revision the integrity descriptor records.
const REVISION_250: u16 = 0x0250;

/// An allocation descriptor of a file entry.
#[derive(Debug, Clone, Copy)]
pub(crate) enum EntryExtent {
    /// A short_ad (ECMA-167 4/14.14.1): in the partition the entry is recorded in.
    Short { block: u32, length: u32 },
    /// A long_ad (ECMA-167 4/14.14.2): in the partition `partition` refers to.
    Long { block: u32, length: u32, partition: u16 },
}

impl EntryExtent {
    fn size(&self) -> usize {
        match self {
            EntryExtent::Short { .. } => 8,
            EntryExtent::Long { .. } => 16,
        }
    }
}

/// What an extended file entry records.
pub(crate) struct EntryParams<'a> {
    /// The block it is recorded at, in its partition.
    pub(crate) location: u32,
    /// ECMA-167 4/14.6.6: 4 a directory, 5 a file; UDF 2.2.13: 250 the metadata file, 251 its mirror.
    pub(crate) file_type: u8,
    /// ICB tag flags (ECMA-167 4/14.6.8): 0 short_ad, 1 long_ad.
    pub(crate) icb_flags: u16,
    /// The parent's file entry (ECMA-167 4/14.6.7), as partition reference and block.
    pub(crate) parent: (u16, u32),
    pub(crate) info_len: u64,
    pub(crate) logical_blocks: u64,
    pub(crate) unique_id: u64,
    pub(crate) link_count: u16,
    pub(crate) unix_time: i64,
    pub(crate) extents: &'a [EntryExtent],
}

/// What a file identifier descriptor records.
pub(crate) struct FidParams<'a> {
    pub(crate) location: u32,
    pub(crate) characteristics: u8,
    /// The name, or `None` for the parent entry.
    pub(crate) name: Option<&'a str>,
    pub(crate) icb_partition: u16,
    pub(crate) icb_block: u32,
    /// The low 32 bits of the named entry's unique ID, in the long_ad's implementation use (UDF 2.3.4.3).
    pub(crate) icb_unique_id: u32,
}

/// What the logical volume descriptor records.
pub(crate) struct LvdParams<'a> {
    pub(crate) location: u32,
    pub(crate) vds_number: u32,
    pub(crate) label: &'a str,
    /// The file set descriptor's block in the metadata partition.
    pub(crate) fsd_block: u32,
    /// The integrity sequence: (sector, length in bytes).
    pub(crate) integrity: (u32, u32),
    /// The metadata file's and its mirror's file entries, blocks of the physical partition.
    pub(crate) metadata_file: u32,
    pub(crate) metadata_mirror: u32,
}

/// What the logical volume integrity descriptor records.
pub(crate) struct LvidParams {
    pub(crate) location: u32,
    pub(crate) unix_time: i64,
    pub(crate) next_unique_id: u64,
    pub(crate) files: u32,
    pub(crate) dirs: u32,
    /// The physical partition's and the metadata partition's sizes in blocks.
    pub(crate) physical_blocks: u32,
    pub(crate) metadata_blocks: u32,
}

/// A sector buffer.
type Sector = [u8; SECTOR_SIZE];

/// The primary volume descriptor (ECMA-167 3/10.1), version 3.
pub(crate) fn pvd(location: u32, vds_number: u32, label: &str, unix_time: i64, imp: &str) -> Sector {
    let mut buf = [0u8; SECTOR_SIZE];
    put_u32(&mut buf, 16, vds_number);
    put_u32(&mut buf, 20, 0);
    put_bytes(&mut buf, 24, &dstring(label, 32));
    put_u16(&mut buf, 56, 1);
    put_u16(&mut buf, 58, 1);
    put_u16(&mut buf, 60, 2);
    put_u16(&mut buf, 62, 2);
    put_u32(&mut buf, 64, 1);
    put_u32(&mut buf, 68, 1);
    put_bytes(&mut buf, 72, &dstring(label, 128)); // volume set identifier
    put_charspec_cs0_at(&mut buf, 200);
    put_charspec_cs0_at(&mut buf, 264);
    put_entity_at(&mut buf, 344, imp, &[]);
    put_bytes(&mut buf, 376, &time::udf_timestamp(unix_time));
    put_entity_at(&mut buf, 388, imp, &[]);
    finish_tag(&mut buf, 1, 3, location, 496);
    buf
}

/// The implementation use volume descriptor with the logical volume information (UDF 2.2.7).
pub(crate) fn iuvd(location: u32, vds_number: u32, label: &str, imp: &str) -> Sector {
    let mut buf = [0u8; SECTOR_SIZE];
    put_u32(&mut buf, 16, vds_number);
    put_entity_at(&mut buf, 20, "*UDF LV Info", &SUFFIX_250);
    put_charspec_cs0_at(&mut buf, 52);
    put_bytes(&mut buf, 116, &dstring(label, 128));
    put_bytes(&mut buf, 244, &dstring("", 36));
    put_bytes(&mut buf, 280, &dstring("", 36));
    put_bytes(&mut buf, 316, &dstring("", 36));
    put_entity_at(&mut buf, 352, imp, &[]);
    finish_tag(&mut buf, 4, 3, location, 496);
    buf
}

/// The partition descriptor (ECMA-167 3/10.5): partition 0, read only, contents `+NSR03`.
pub(crate) fn pd(location: u32, vds_number: u32, start_sector: u32, length_sectors: u32, imp: &str) -> Sector {
    let mut buf = [0u8; SECTOR_SIZE];
    put_u32(&mut buf, 16, vds_number);
    put_u16(&mut buf, 20, 1);
    put_u16(&mut buf, 22, 0);
    put_entity_at(&mut buf, 24, "+NSR03", &SUFFIX_250);
    put_u32(&mut buf, 184, 1);
    put_u32(&mut buf, 188, start_sector);
    put_u32(&mut buf, 192, length_sectors);
    put_entity_at(&mut buf, 196, imp, &[]);
    finish_tag(&mut buf, 5, 3, location, 496);
    buf
}

/// The logical volume descriptor (ECMA-167 3/10.6, UDF 2.2.4) with two partition maps: type 1 for
/// partition 0 (reference 0), and the metadata partition map of UDF 2.2.10 on partition 0
/// (reference 1), allocation and alignment units of 32 blocks, no bitmap file.
pub(crate) fn lvd(params: &LvdParams<'_>, imp: &str) -> Sector {
    let mut buf = [0u8; SECTOR_SIZE];
    put_u32(&mut buf, 16, params.vds_number);
    put_charspec_cs0_at(&mut buf, 20);
    put_bytes(&mut buf, 84, &dstring(params.label, 128));
    put_u32(&mut buf, 212, SECTOR_SIZE as u32);
    put_entity_at(&mut buf, 216, DOMAIN_ID, &SUFFIX_250);
    put_long_ad_at(&mut buf, 248, SECTOR_SIZE as u32, params.fsd_block, 1);
    put_u32(&mut buf, 264, 70); // map table length: 6 + 64
    put_u32(&mut buf, 268, 2);
    put_entity_at(&mut buf, 272, imp, &[]);
    put_extent_ad_at(&mut buf, 432, params.integrity.1, params.integrity.0);
    // Type 1 partition map.
    put_u8(&mut buf, 440, 1);
    put_u8(&mut buf, 441, 6);
    put_u16(&mut buf, 442, 1);
    put_u16(&mut buf, 444, 0);
    // Metadata partition map.
    let map = 446;
    put_u8(&mut buf, map, 2);
    put_u8(&mut buf, map + 1, 64);
    put_entity_at(&mut buf, map + 4, "*UDF Metadata Partition", &SUFFIX_250);
    put_u16(&mut buf, map + 36, 1); // volume sequence number
    put_u16(&mut buf, map + 38, 0); // partition number
    put_u32(&mut buf, map + 40, params.metadata_file);
    put_u32(&mut buf, map + 44, params.metadata_mirror);
    put_u32(&mut buf, map + 48, u32::MAX); // no metadata bitmap file
    put_u32(&mut buf, map + 52, 32); // allocation unit size
    put_u16(&mut buf, map + 56, 32); // alignment unit size
    put_u8(&mut buf, map + 58, 0); // flags
    finish_tag(&mut buf, 6, 3, params.location, 494);
    buf
}

/// The unallocated space descriptor (ECMA-167 3/10.8) with no extents.
pub(crate) fn usd(location: u32, vds_number: u32) -> Sector {
    let mut buf = [0u8; SECTOR_SIZE];
    put_u32(&mut buf, 16, vds_number);
    put_u32(&mut buf, 20, 0);
    finish_tag(&mut buf, 7, 3, location, 8);
    buf
}

/// The logical volume integrity descriptor (ECMA-167 3/10.10, UDF 2.2.6): closed, two partitions,
/// the UDF 2.50 revisions.
pub(crate) fn lvid(params: &LvidParams, imp: &str) -> Sector {
    let mut buf = [0u8; SECTOR_SIZE];
    put_bytes(&mut buf, 16, &time::udf_timestamp(params.unix_time));
    put_u32(&mut buf, 28, 1);
    put_u64(&mut buf, 40, params.next_unique_id);
    put_u32(&mut buf, 72, 2); // number of partitions
    put_u32(&mut buf, 76, 46);
    put_u32(&mut buf, 80, 0); // free space table, partition 0
    put_u32(&mut buf, 84, 0); // free space table, partition 1
    put_u32(&mut buf, 88, params.physical_blocks); // size table
    put_u32(&mut buf, 92, params.metadata_blocks);
    put_entity_at(&mut buf, 96, imp, &[]);
    put_u32(&mut buf, 128, params.files);
    put_u32(&mut buf, 132, params.dirs);
    put_u16(&mut buf, 136, REVISION_250);
    put_u16(&mut buf, 138, REVISION_250);
    put_u16(&mut buf, 140, REVISION_250);
    finish_tag(&mut buf, 9, 3, params.location, 126);
    buf
}

/// The file set descriptor (ECMA-167 4/14.1) at metadata block `location`, the root's entry at
/// metadata block `root_icb_block`.
pub(crate) fn fsd(location: u32, label: &str, root_icb_block: u32, unix_time: i64) -> Sector {
    let mut buf = [0u8; SECTOR_SIZE];
    put_bytes(&mut buf, 16, &time::udf_timestamp(unix_time));
    put_u16(&mut buf, 28, 3);
    put_u16(&mut buf, 30, 3);
    put_u32(&mut buf, 32, 1);
    put_u32(&mut buf, 36, 1);
    put_u32(&mut buf, 40, 0);
    put_u32(&mut buf, 44, 0);
    put_charspec_cs0_at(&mut buf, 48);
    put_bytes(&mut buf, 112, &dstring(label, 128));
    put_charspec_cs0_at(&mut buf, 240);
    put_bytes(&mut buf, 304, &dstring(label, 32));
    put_bytes(&mut buf, 336, &dstring("", 32));
    put_bytes(&mut buf, 368, &dstring("", 32));
    put_long_ad_at(&mut buf, 400, SECTOR_SIZE as u32, root_icb_block, 1);
    put_entity_at(&mut buf, 416, DOMAIN_ID, &SUFFIX_250);
    finish_tag(&mut buf, 256, 3, location, 496);
    buf
}

/// An extended file entry (ECMA-167 4/14.17), tag 266, as UDF 2.50 readers expect for the metadata
/// files and every other entry: no extended attributes and no named streams, so the object size is
/// the information length.
pub(crate) fn file_entry(params: &EntryParams<'_>, imp: &str) -> Result<Vec<u8>, Error> {
    let too_long = |length: u32| length > crate::desc::MAX_AD_LENGTH;
    if params.extents.iter().any(|e| match *e {
        EntryExtent::Short { length, .. } | EntryExtent::Long { length, .. } => too_long(length),
    }) {
        // The metadata of more than about 500 000 files and directories would need this.
        return Err(invalid_input("an extent is longer than an allocation descriptor holds"));
    }
    let l_ad: usize = params.extents.iter().map(EntryExtent::size).sum();
    let len = EFE_BASE + l_ad;
    if len > SECTOR_SIZE {
        return Err(invalid_input("a file needs more allocation descriptors than its file entry holds"));
    }
    let mut buf = vec![0u8; len];
    put_u32(&mut buf, 16, 0);
    put_u16(&mut buf, 20, 4);
    put_u16(&mut buf, 22, 0);
    put_u16(&mut buf, 24, 1);
    put_u8(&mut buf, 27, params.file_type);
    put_u16(&mut buf, 28, params.parent.0); // parent ICB location: lb_addr, block then partition
    put_u32(&mut buf, 30, params.parent.1);
    put_u16(&mut buf, 34, params.icb_flags);
    put_u32(&mut buf, 36, u32::MAX);
    put_u32(&mut buf, 40, u32::MAX);
    put_u32(&mut buf, 44, 0x14A5);
    put_u16(&mut buf, 48, params.link_count);
    put_u64(&mut buf, 56, params.info_len);
    put_u64(&mut buf, 64, params.info_len); // object size
    put_u64(&mut buf, 72, params.logical_blocks);
    let stamp = time::udf_timestamp(params.unix_time);
    for at in [80, 92, 104, 116] {
        put_bytes(&mut buf, at, &stamp); // access, modification, creation, attribute
    }
    put_u32(&mut buf, 128, 1); // checkpoint
    put_entity_at(&mut buf, 168, imp, &[]);
    put_u64(&mut buf, 200, params.unique_id);
    put_u32(&mut buf, 208, 0);
    put_u32(&mut buf, 212, u32::try_from(l_ad).unwrap_or(0));
    let mut off = EFE_BASE;
    for extent in params.extents {
        match *extent {
            EntryExtent::Short { block, length } => {
                put_u32(&mut buf, off, length);
                put_u32(&mut buf, off + 4, block);
            }
            EntryExtent::Long { block, length, partition } => put_long_ad_at(&mut buf, off, length, block, partition),
        }
        off += extent.size();
    }
    finish_tag(&mut buf, 266, 3, params.location, len - 16);
    Ok(buf)
}

/// A file identifier descriptor (ECMA-167 4/14.4), version 3.
pub(crate) fn fid(params: &FidParams<'_>) -> Result<Vec<u8>, Error> {
    let id = params.name.map(crate::desc::fid_identifier).unwrap_or_default();
    let id_len = u8::try_from(id.len()).map_err(|_| invalid_input(format!("the name {:?} is too long for UDF", params.name.unwrap_or_default())))?;
    let len = (38 + id.len()).next_multiple_of(4);
    let mut buf = vec![0u8; len];
    put_u16(&mut buf, 16, 1);
    put_u8(&mut buf, 18, params.characteristics);
    put_u8(&mut buf, 19, id_len);
    put_long_ad_at(&mut buf, 20, SECTOR_SIZE as u32, params.icb_block, params.icb_partition);
    put_u32(&mut buf, 32, params.icb_unique_id);
    put_u16(&mut buf, 36, 0);
    put_bytes(&mut buf, 38, &id);
    finish_tag(&mut buf, 257, 3, params.location, len - 16);
    Ok(buf)
}
