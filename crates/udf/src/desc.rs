//! UDF descriptors: the parts every descriptor shares (ECMA-167 1/7 and 3/7, OSTA UDF 2.1) and the
//! UDF 1.02 (NSR02) descriptors of a bridge image.
//!
//! Every builder writes at fixed offsets into a buffer of a fixed size; the offsets are the
//! specification's, cited at each builder.

use crate::{Error, invalid_input, time};

/// ECMA-167 2/9.1: the character set information of OSTA CS0 (UDF 2.1.2).
const CS0_IDENTIFIER: &[u8] = b"OSTA Compressed Unicode";
/// The entity identifier suffix of a UDF 1.02 "UDF identifier" (UDF 2.1.5.3): the revision, 0x0102.
pub(crate) const UDF_SUFFIX_102: [u8; 8] = [0x02, 0x01, 0, 0, 0, 0, 0, 0];
/// The domain identifier suffix of UDF 1.02 (UDF 2.1.5.3): the revision, then the domain flags with
/// hard and soft write protection set, since a pressed or finalised disc is read-only.
const DOMAIN_SUFFIX_102: [u8; 8] = [0x02, 0x01, 0x03, 0, 0, 0, 0, 0];
/// The domain identifier (UDF 2.1.5.2).
pub(crate) const DOMAIN_ID: &str = "*OSTA UDF Compliant";
/// The most short allocation descriptors a UDF 1.02 file entry holds here: a file entry is one
/// logical block (ECMA-167 4/14.9), 176 bytes of fields and 8 bytes a descriptor.
pub(crate) const MAX_SHORT_ADS: usize = 100;
/// The longest extent an allocation descriptor holds that ends on a block: its length has 30 bits
/// (ECMA-167 4/14.14.1.1).
pub(crate) const MAX_EXTENT_BYTES: u64 = 0x3FFF_F800;
/// The largest length an allocation descriptor's 30 bits hold; the two bits above are its type.
pub(crate) const MAX_AD_LENGTH: u32 = 0x3FFF_FFFF;

/// A byte extent at a logical block of the partition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Extent {
    /// Partition-relative logical block number.
    pub(crate) lbn: u32,
    /// Length in bytes.
    pub(crate) len: u32,
}

/// One file identifier descriptor to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fid {
    /// The file's name, or `None` for the parent directory entry.
    pub(crate) name: Option<String>,
    /// Whether the entry is a directory.
    pub(crate) is_dir: bool,
    /// The logical block of the entry's file entry.
    pub(crate) icb_lbn: u32,
}

/// The CRC of a descriptor tag (ECMA-167 1/7.2.6): CRC-ITU-T, polynomial 0x1021, initial value 0,
/// most significant bit first, no final inversion.
pub(crate) fn crc_itu(data: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for byte in data {
        crc ^= u16::from(*byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
        }
    }
    crc
}

/// The tag checksum (ECMA-167 3/7.2.3): the sum modulo 256 of the tag's bytes but byte 4.
pub(crate) fn tag_checksum(tag: &[u8]) -> u8 {
    let mut sum = 0u8;
    for (index, byte) in tag.iter().take(16).enumerate() {
        if index != 4 {
            sum = sum.wrapping_add(*byte);
        }
    }
    sum
}

/// Writes the 16-byte descriptor tag (ECMA-167 3/7.2) at the start of `buf`: identifier, descriptor
/// version, serial number 0, the CRC of the `body_len` bytes after the tag, and the tag location;
/// then the checksum. Version 2 is NSR02 (UDF 1.02), 3 is NSR03 (UDF 2.00 and later).
pub(crate) fn finish_tag(buf: &mut [u8], tag_id: u16, version: u16, location: u32, body_len: usize) {
    put_u16(buf, 0, tag_id);
    put_u16(buf, 2, version);
    put_u8(buf, 4, 0);
    put_u8(buf, 5, 0);
    put_u16(buf, 6, 0);
    let crc = 16usize.checked_add(body_len).and_then(|end| buf.get(16..end)).map_or(0, crc_itu);
    put_u16(buf, 8, crc);
    put_u16(buf, 10, u16::try_from(body_len).unwrap_or(u16::MAX));
    put_u32(buf, 12, location);
    let sum = buf.get(..16).map_or(0, tag_checksum);
    put_u8(buf, 4, sum);
}

/// A dstring of `field_len` bytes (ECMA-167 1/7.2.12) in OSTA CS0 (UDF 2.1.1, 2.1.3).
///
/// Byte 0 is the compression identifier: 8 (one byte a character) when every character is
/// Latin-1 (U+0000 to U+00FF), else 16 (two bytes a character, high byte first); a character
/// outside the Basic Multilingual Plane becomes `_`. Characters that do not fit are dropped, the
/// field is padded with zeros, and its last byte is the number of bytes used, the compression
/// identifier included. Empty text gives a field of zeros.
pub(crate) fn dstring(text: &str, field_len: usize) -> Vec<u8> {
    if field_len == 0 {
        return Vec::new();
    }
    if text.is_empty() {
        return vec![0u8; field_len];
    }
    if field_len == 1 {
        return vec![1u8];
    }
    let mut out = vec![0u8; field_len];
    let room = field_len - 2;
    let mut used = 1usize;
    if is_latin1(text) {
        put_u8(&mut out, 0, 8);
        for (index, ch) in text.chars().take(room).enumerate() {
            put_u8(&mut out, 1 + index, u8::try_from(u32::from(ch)).unwrap_or(b'_'));
            used += 1;
        }
    } else {
        put_u8(&mut out, 0, 16);
        for (index, ch) in text.chars().take(room / 2).enumerate() {
            let unit = u16::try_from(u32::from(ch)).unwrap_or(u16::from(b'_'));
            put_bytes(&mut out, 1 + 2 * index, &unit.to_be_bytes());
            used += 2;
        }
    }
    put_u8(&mut out, field_len - 1, u8::try_from(used).unwrap_or(u8::MAX));
    out
}

/// Whether every character of `text` is Latin-1.
pub(crate) fn is_latin1(text: &str) -> bool {
    text.chars().all(|ch| u32::from(ch) <= 0xFF)
}

/// The file identifier of a file identifier descriptor (UDF 2.1.1, OSTA CS0): compression
/// identifier 8 and one byte a character when every character is Latin-1, else 16 and the UTF-16
/// code units, high byte first. No length byte, no padding.
pub(crate) fn fid_identifier(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len().saturating_add(1));
    if is_latin1(text) {
        out.push(8);
        out.extend(text.chars().map(|ch| u8::try_from(u32::from(ch)).unwrap_or(b'_')));
    } else {
        out.push(16);
        for unit in text.encode_utf16() {
            out.extend_from_slice(&unit.to_be_bytes());
        }
    }
    out
}

/// A 32-byte entity identifier (ECMA-167 1/7.4): flags 0, `id` in ASCII padded with zeros to 23
/// bytes (other characters become `_`), and up to 8 bytes of `suffix`.
pub(crate) fn entity_id(id: &str, suffix: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (slot, ch) in out.iter_mut().skip(1).take(23).zip(id.chars()) {
        *slot = if ch.is_ascii() { ch as u8 } else { b'_' };
    }
    for (slot, byte) in out.iter_mut().skip(24).zip(suffix.iter().take(8)) {
        *slot = *byte;
    }
    out
}

/// A volume structure descriptor of the volume recognition sequence (ECMA-167 2/9.1): structure type
/// 0, the five-byte identifier (`BEA01`, `NSR02`, `NSR03`, `TEA01`), version 1.
pub(crate) fn vrs_sector(ident: &[u8; 5]) -> [u8; 2048] {
    let mut out = [0u8; 2048];
    put_bytes(&mut out, 1, ident);
    put_u8(&mut out, 6, 1);
    out
}

/// The primary volume descriptor (ECMA-167 3/10.1, UDF 2.2.2), tag 1, 512 bytes.
pub(crate) fn primary_volume_descriptor(location: u32, label: &str, set_id: &str, unix_time: i64, imp: &str) -> [u8; 2048] {
    let mut out = [0u8; 2048];
    put_u32(&mut out, 16, 0); // volume descriptor sequence number
    put_u32(&mut out, 20, 0); // primary volume descriptor number
    put_dstring_at(&mut out, 24, label, 32);
    put_u16(&mut out, 56, 1); // volume sequence number
    put_u16(&mut out, 58, 1); // maximum volume sequence number
    put_u16(&mut out, 60, 2); // interchange level
    put_u16(&mut out, 62, 2); // maximum interchange level
    put_u32(&mut out, 64, 1); // character set list: CS0
    put_u32(&mut out, 68, 1);
    put_dstring_at(&mut out, 72, set_id, 128);
    put_charspec_cs0_at(&mut out, 200);
    put_charspec_cs0_at(&mut out, 264);
    put_entity_at(&mut out, 344, imp, &[]); // application identifier
    put_bytes(&mut out, 376, &time::udf_timestamp(unix_time));
    put_entity_at(&mut out, 388, imp, &[]);
    finish_tag(&mut out, 1, 2, location, 496);
    out
}

/// The implementation use volume descriptor carrying the logical volume information (UDF 2.2.7), tag
/// 4: its logical volume identifier is the volume's name.
pub(crate) fn implementation_use_volume_descriptor(location: u32, label: &str, imp: &str) -> [u8; 2048] {
    let mut out = [0u8; 2048];
    put_u32(&mut out, 16, 1);
    put_entity_at(&mut out, 20, "*UDF LV Info", &UDF_SUFFIX_102);
    put_charspec_cs0_at(&mut out, 52);
    put_dstring_at(&mut out, 116, label, 128);
    put_dstring_at(&mut out, 244, "", 36);
    put_dstring_at(&mut out, 280, "", 36);
    put_dstring_at(&mut out, 316, "", 36);
    put_entity_at(&mut out, 352, imp, &[]);
    finish_tag(&mut out, 4, 2, location, 496);
    out
}

/// The partition descriptor (ECMA-167 3/10.5, UDF 2.2.14), tag 5: partition 0, read-only access,
/// `length_sectors` from `start_sector`, contents `+NSR02`.
pub(crate) fn partition_descriptor(location: u32, start_sector: u32, length_sectors: u32, imp: &str) -> [u8; 2048] {
    let mut out = [0u8; 2048];
    put_u32(&mut out, 16, 2);
    put_u16(&mut out, 20, 1); // partition flags: allocated
    put_u16(&mut out, 22, 0); // partition number
    put_entity_at(&mut out, 24, "+NSR02", &[]);
    put_u32(&mut out, 184, 1); // access type: read only
    put_u32(&mut out, 188, start_sector);
    put_u32(&mut out, 192, length_sectors);
    put_entity_at(&mut out, 196, imp, &[]);
    finish_tag(&mut out, 5, 2, location, 496);
    out
}

/// The logical volume descriptor (ECMA-167 3/10.6, UDF 2.2.4), tag 6, 446 bytes: 2048-byte blocks,
/// the file set descriptor at `fsd_lbn`, the integrity sequence at `lvid_extent` (bytes, sector)
/// and one type 1 partition map for partition 0.
pub(crate) fn logical_volume_descriptor(location: u32, label: &str, fsd_lbn: u32, lvid_extent: (u32, u32), imp: &str) -> [u8; 2048] {
    let mut out = [0u8; 2048];
    put_u32(&mut out, 16, 3);
    put_charspec_cs0_at(&mut out, 20);
    put_dstring_at(&mut out, 84, label, 128);
    put_u32(&mut out, 212, 2048);
    put_entity_at(&mut out, 216, DOMAIN_ID, &DOMAIN_SUFFIX_102);
    put_long_ad_at(&mut out, 248, 2048, fsd_lbn, 0);
    put_u32(&mut out, 264, 6); // map table length
    put_u32(&mut out, 268, 1); // number of partition maps
    put_entity_at(&mut out, 272, imp, &[]);
    put_extent_ad_at(&mut out, 432, lvid_extent.0, lvid_extent.1);
    put_u8(&mut out, 440, 1); // type 1 partition map (ECMA-167 3/10.7.2)
    put_u8(&mut out, 441, 6);
    put_u16(&mut out, 442, 1); // volume sequence number
    put_u16(&mut out, 444, 0); // partition number
    finish_tag(&mut out, 6, 2, location, 430);
    out
}

/// The unallocated space descriptor (ECMA-167 3/10.8), tag 7, with no extents.
pub(crate) fn unallocated_space_descriptor(location: u32) -> [u8; 2048] {
    let mut out = [0u8; 2048];
    put_u32(&mut out, 16, 4);
    put_u32(&mut out, 20, 0);
    finish_tag(&mut out, 7, 2, location, 8);
    out
}

/// The terminating descriptor (ECMA-167 3/10.9 and 4/14.2), tag 8.
pub(crate) fn terminating_descriptor(location: u32, version: u16) -> [u8; 2048] {
    let mut out = [0u8; 2048];
    finish_tag(&mut out, 8, version, location, 496);
    out
}

/// The anchor volume descriptor pointer (ECMA-167 3/10.2), tag 2: the main and reserve volume
/// descriptor sequences as (length in bytes, sector).
pub(crate) fn anchor(location: u32, version: u16, main_vds: (u32, u32), reserve_vds: (u32, u32)) -> [u8; 2048] {
    let mut out = [0u8; 2048];
    put_extent_ad_at(&mut out, 16, main_vds.0, main_vds.1);
    put_extent_ad_at(&mut out, 24, reserve_vds.0, reserve_vds.1);
    finish_tag(&mut out, 2, version, location, 496);
    out
}

/// The logical volume integrity descriptor (ECMA-167 3/10.10, UDF 2.2.6), tag 9, 134 bytes: closed,
/// with the next unique ID, the partition's size and the UDF 1.02 implementation use (UDF 2.2.6.4:
/// the numbers of files and directories and the UDF revisions).
pub(crate) fn logical_volume_integrity(location: u32, unix_time: i64, counts: Counts, partition_size: u32, imp: &str) -> [u8; 2048] {
    let mut out = [0u8; 2048];
    put_bytes(&mut out, 16, &time::udf_timestamp(unix_time));
    put_u32(&mut out, 28, 1); // integrity type: close
    put_extent_ad_at(&mut out, 32, 0, 0);
    put_u64(&mut out, 40, counts.next_unique_id);
    put_u32(&mut out, 72, 1); // number of partitions
    put_u32(&mut out, 76, 46); // length of implementation use
    put_u32(&mut out, 80, 0); // free space table
    put_u32(&mut out, 84, partition_size); // size table
    put_entity_at(&mut out, 88, imp, &[]);
    put_u32(&mut out, 120, counts.files);
    put_u32(&mut out, 124, counts.dirs);
    put_u16(&mut out, 128, 0x0102); // minimum UDF read revision
    put_u16(&mut out, 130, 0x0102); // minimum UDF write revision
    put_u16(&mut out, 132, 0x0102); // maximum UDF write revision
    finish_tag(&mut out, 9, 2, location, 118);
    out
}

/// What the integrity descriptor counts.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Counts {
    pub(crate) next_unique_id: u64,
    pub(crate) files: u32,
    pub(crate) dirs: u32,
}

/// The file set descriptor (ECMA-167 4/14.1, UDF 2.3.2), tag 256, at partition block `lbn`, with the
/// root directory's file entry at partition block `root_icb_lbn`.
pub(crate) fn file_set_descriptor(lbn: u32, unix_time: i64, label: &str, root_icb_lbn: u32) -> [u8; 2048] {
    let mut out = [0u8; 2048];
    put_bytes(&mut out, 16, &time::udf_timestamp(unix_time));
    put_u16(&mut out, 28, 3); // interchange level
    put_u16(&mut out, 30, 3);
    put_u32(&mut out, 32, 1); // character set list
    put_u32(&mut out, 36, 1);
    put_u32(&mut out, 40, 0); // file set number
    put_u32(&mut out, 44, 0); // file set descriptor number
    put_charspec_cs0_at(&mut out, 48);
    put_dstring_at(&mut out, 112, label, 128);
    put_charspec_cs0_at(&mut out, 240);
    put_dstring_at(&mut out, 304, label, 32);
    put_dstring_at(&mut out, 336, "", 32);
    put_dstring_at(&mut out, 368, "", 32);
    put_long_ad_at(&mut out, 400, 2048, root_icb_lbn, 0);
    put_entity_at(&mut out, 416, DOMAIN_ID, &DOMAIN_SUFFIX_102);
    put_long_ad_at(&mut out, 448, 0, 0, 0);
    finish_tag(&mut out, 256, 2, lbn, 496);
    out
}

/// What a file entry records about its file.
#[derive(Clone, Copy, Debug)]
pub(crate) struct EntryInfo {
    pub(crate) is_dir: bool,
    /// The information length (ECMA-167 4/14.9.10): the file's size, or a directory's identifiers'.
    pub(crate) info_len: u64,
    pub(crate) unique_id: u64,
    /// The number of identifiers that name this entry (ECMA-167 4/14.9.6).
    pub(crate) link_count: u16,
    pub(crate) unix_time: i64,
}

/// A UDF 1.02 file entry (ECMA-167 4/14.9, UDF 2.3.6), tag 261, at partition block `lbn`: strategy 4,
/// short allocation descriptors for `extents`, every user allowed to read and execute, no owner.
pub(crate) fn file_entry(lbn: u32, info: EntryInfo, extents: &[Extent], imp: &str) -> Result<Vec<u8>, Error> {
    if extents.len() > MAX_SHORT_ADS {
        return Err(invalid_input("a file needs more allocation descriptors than its file entry holds"));
    }
    if extents.iter().any(|e| e.len > MAX_AD_LENGTH) {
        return Err(invalid_input("an extent is longer than an allocation descriptor holds"));
    }
    let blocks: u64 = extents.iter().map(|e| u64::from(e.len).div_ceil(2048)).sum();
    let mut out = vec![0u8; 176 + 8 * extents.len()];
    put_u32(&mut out, 16, 0); // ICB tag: prior recorded direct entries
    put_u16(&mut out, 20, 4); // strategy type 4
    put_u16(&mut out, 22, 0);
    put_u16(&mut out, 24, 1); // maximum number of entries
    put_u8(&mut out, 27, if info.is_dir { 4 } else { 5 });
    put_u16(&mut out, 34, 0); // flags: short allocation descriptors
    put_u32(&mut out, 36, u32::MAX); // uid
    put_u32(&mut out, 40, u32::MAX); // gid
    put_u32(&mut out, 44, 0x14A5); // permissions: read and execute for everyone
    put_u16(&mut out, 48, info.link_count);
    put_u64(&mut out, 56, info.info_len);
    put_u64(&mut out, 64, blocks);
    let stamp = time::udf_timestamp(info.unix_time);
    put_bytes(&mut out, 72, &stamp);
    put_bytes(&mut out, 84, &stamp);
    put_bytes(&mut out, 96, &stamp);
    put_u32(&mut out, 108, 1); // checkpoint
    put_entity_at(&mut out, 128, imp, &[]);
    put_u64(&mut out, 160, info.unique_id);
    put_u32(&mut out, 168, 0); // length of extended attributes
    put_u32(&mut out, 172, u32::try_from(8 * extents.len()).unwrap_or(0));
    for (index, extent) in extents.iter().enumerate() {
        put_u32(&mut out, 176 + 8 * index, extent.len);
        put_u32(&mut out, 180 + 8 * index, extent.lbn);
    }
    let body_len = out.len() - 16;
    finish_tag(&mut out, 261, 2, lbn, body_len);
    Ok(out)
}

/// The length in bytes of a file identifier descriptor naming `name` (`None`: the parent entry):
/// 38 bytes of fields and the identifier, padded to a multiple of 4 (ECMA-167 4/14.4.9).
pub(crate) fn fid_len(name: Option<&str>) -> Result<usize, Error> {
    let ident = name.map_or(0, |name| fid_identifier(name).len());
    if ident > 255 {
        return Err(invalid_input(format!("the name {:?} is too long for UDF", name.unwrap_or_default())));
    }
    Ok((38 + ident).next_multiple_of(4))
}

/// UDF 1.02 file identifier descriptors (ECMA-167 4/14.4, UDF 2.3.4), tag 257, for a directory whose
/// identifiers start at partition block `first_lbn`. Each tag records the block that holds its first
/// byte. The parent entry is marked both Parent and Directory, since its file entry is a directory's.
pub(crate) fn file_identifier_descriptors(first_lbn: u32, fids: &[Fid]) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    for fid in fids {
        let ident = fid.name.as_deref().map(fid_identifier).unwrap_or_default();
        let len = fid_len(fid.name.as_deref())?;
        let mut buf = vec![0u8; len];
        let characteristics = match (&fid.name, fid.is_dir) {
            (None, _) => 0x0A,
            (Some(_), true) => 0x02,
            (Some(_), false) => 0,
        };
        put_u16(&mut buf, 16, 1); // file version number
        put_u8(&mut buf, 18, characteristics);
        put_u8(&mut buf, 19, u8::try_from(ident.len()).unwrap_or(u8::MAX));
        put_long_ad_at(&mut buf, 20, 2048, fid.icb_lbn, 0);
        put_u16(&mut buf, 36, 0); // length of implementation use
        put_bytes(&mut buf, 38, &ident);
        let block = u32::try_from(out.len() / 2048).map_err(|_| invalid_input("a directory is too large"))?;
        finish_tag(&mut buf, 257, 2, first_lbn.wrapping_add(block), len - 16);
        out.extend_from_slice(&buf);
    }
    Ok(out)
}

/// Writes `data` at `offset` when the whole range lies in `buf`.
pub(crate) fn put_bytes(buf: &mut [u8], offset: usize, data: &[u8]) {
    if let Some(dst) = offset.checked_add(data.len()).and_then(|end| buf.get_mut(offset..end)) {
        dst.copy_from_slice(data);
    }
}

pub(crate) fn put_u8(buf: &mut [u8], offset: usize, value: u8) {
    put_bytes(buf, offset, &[value]);
}

pub(crate) fn put_u16(buf: &mut [u8], offset: usize, value: u16) {
    put_bytes(buf, offset, &value.to_le_bytes());
}

pub(crate) fn put_u32(buf: &mut [u8], offset: usize, value: u32) {
    put_bytes(buf, offset, &value.to_le_bytes());
}

pub(crate) fn put_u64(buf: &mut [u8], offset: usize, value: u64) {
    put_bytes(buf, offset, &value.to_le_bytes());
}

/// An extent_ad (ECMA-167 3/7.1): length in bytes, then sector.
pub(crate) fn put_extent_ad_at(buf: &mut [u8], offset: usize, length: u32, location: u32) {
    put_u32(buf, offset, length);
    put_u32(buf, offset.saturating_add(4), location);
}

/// A long_ad (ECMA-167 4/14.14.2): length, logical block, partition reference; implementation use 0.
pub(crate) fn put_long_ad_at(buf: &mut [u8], offset: usize, length: u32, lbn: u32, partition: u16) {
    put_u32(buf, offset, length);
    put_u32(buf, offset.saturating_add(4), lbn);
    put_u16(buf, offset.saturating_add(8), partition);
}

pub(crate) fn put_dstring_at(buf: &mut [u8], offset: usize, text: &str, field_len: usize) {
    put_bytes(buf, offset, &dstring(text, field_len));
}

pub(crate) fn put_entity_at(buf: &mut [u8], offset: usize, id: &str, suffix: &[u8]) {
    put_bytes(buf, offset, &entity_id(id, suffix));
}

/// A charspec (ECMA-167 1/7.2.1) of OSTA CS0: type 0 and "OSTA Compressed Unicode".
pub(crate) fn put_charspec_cs0_at(buf: &mut [u8], offset: usize) {
    put_u8(buf, offset, 0);
    put_bytes(buf, offset.saturating_add(1), CS0_IDENTIFIER);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tag_crc_matches_the_example_of_ecma_167() {
        // ECMA-167 1/7.2.6: the CRC of the bytes 70 6A 77 is 3299.
        assert_eq!(crc_itu(&[0x70, 0x6A, 0x77]), 0x3299);
    }

    #[test]
    fn dstrings_keep_latin1_in_one_byte_and_other_text_in_two() {
        let d = dstring("Café", 32);
        assert_eq!(&d[0..5], &[8, b'C', b'a', b'f', 0xE9]);
        assert_eq!(d[31], 5);
        // U+590F U+306E U+65C5 U+884C, then a space and digits, two bytes each.
        let d = dstring("\u{590F}\u{306E}\u{65C5}\u{884C} 2026", 32);
        assert_eq!(d[0], 16);
        assert_eq!(&d[1..9], &[0x59, 0x0F, 0x30, 0x6E, 0x65, 0xC5, 0x88, 0x4C]);
        assert_eq!(d[31], 1 + 2 * 9);
        // Fifteen two-byte characters fill a 32-byte field; a character outside the BMP becomes `_`.
        assert_eq!(dstring(&"\u{3042}".repeat(20), 32)[31], 31);
        assert_eq!(&dstring("\u{1F3AC}\u{6620}", 32)[1..5], &[0x00, b'_', 0x66, 0x20]);
    }

    #[test]
    fn a_file_entry_with_more_descriptors_than_a_block_holds_is_refused() {
        let info = EntryInfo { is_dir: false, info_len: 0, unique_id: 16, link_count: 1, unix_time: 0 };
        let extents = vec![Extent { lbn: 0, len: 2048 }; MAX_SHORT_ADS + 1];
        assert!(file_entry(0, info, &extents, "*x").is_err());
        assert!(file_entry(0, info, &extents[..MAX_SHORT_ADS], "*x").is_ok_and(|fe| fe.len() <= 2048));
    }
}
