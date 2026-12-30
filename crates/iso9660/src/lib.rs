//! Bounded ECMA-119 ISO 9660 Primary Volume Descriptor and El Torito boot catalog reader.
//!
//! Copyright (c) 2026 BoxCraft contributors.
//! Extracted from BoxCraft, licensed under MIT OR Apache-2.0.
//!
//! Inspects only fixed-size descriptor sectors without mounting, directory traversal, or execution.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::io::{self, Read, Seek, SeekFrom};

/// Logical sector size of an ECMA-119 ISO 9660 volume, in bytes.
pub const BLOCK_BYTES: usize = 2048;

/// First sector containing ISO 9660 volume descriptors (after the 32 KiB system area).
pub const DESCRIPTOR_START_SECTOR: u64 = 16;

/// Byte offset of sector 16 where volume descriptors begin.
pub const DESCRIPTOR_OFFSET: u64 = DESCRIPTOR_START_SECTOR * BLOCK_BYTES as u64;

/// Maximum number of volume descriptor sectors scanned before stopping.
pub const MAX_DESCRIPTOR_SCAN: usize = 16;

/// Maximum byte prefix needed from the start of an image to reach all scanned descriptors.
pub const MAX_PREFIX_BYTES: usize = DESCRIPTOR_OFFSET as usize + MAX_DESCRIPTOR_SCAN * BLOCK_BYTES;

const STANDARD_IDENTIFIER: &[u8; 6] = b"CD001\x01";
const EL_TORITO_SIGNATURE: &[u8; 30] = b"\0CD001\x01EL TORITO SPECIFICATION";
const EL_TORITO_SECTOR: u64 = 17;
const MIN_BOOT_LBA: u32 = 18;

/// Parsed ECMA-119 Primary Volume Descriptor sector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrimaryVolumeDescriptor {
    sector: [u8; BLOCK_BYTES],
}

impl PrimaryVolumeDescriptor {
    /// Raw 2048-byte Primary Volume Descriptor sector.
    pub fn raw_sector(&self) -> &[u8; BLOCK_BYTES] {
        &self.sector
    }

    /// Trimmed ASCII volume identifier from bytes 40..72, if non-empty and printable ASCII.
    pub fn volume_id(&self) -> Option<String> {
        let label = String::from_utf8_lossy(&self.sector[40..72]);
        let label = label.trim_matches([' ', '\0']);
        (!label.is_empty() && label.bytes().all(|b| b.is_ascii_graphic() || b == b' ')).then(|| label.to_owned())
    }

    /// Volume space size in logical blocks, verified against both little-endian and big-endian fields.
    pub fn volume_space_sectors(&self) -> Option<u32> {
        let le = u32::from_le_bytes(self.sector[80..84].try_into().ok()?);
        let be = u32::from_be_bytes(self.sector[84..88].try_into().ok()?);
        (le == be).then_some(le)
    }

    /// Logical block size in bytes, verified against both little-endian and big-endian fields.
    pub fn logical_block_size(&self) -> Option<u16> {
        let le = u16::from_le_bytes(self.sector[128..130].try_into().ok()?);
        let be = u16::from_be_bytes(self.sector[130..132].try_into().ok()?);
        (le == be).then_some(le)
    }

    /// Declared volume size in bytes when the volume has more than 16 sectors and uses 2048-byte blocks.
    pub fn volume_size_bytes(&self) -> Option<u64> {
        let sectors = self.volume_space_sectors()?;
        let sector_size = self.logical_block_size()?;
        (sectors > DESCRIPTOR_START_SECTOR as u32 && usize::from(sector_size) == BLOCK_BYTES).then_some(u64::from(sectors) * u64::from(sector_size))
    }
}

/// Scan up to [`MAX_DESCRIPTOR_SCAN`] sectors starting at sector 16 for the Primary Volume Descriptor.
///
/// The reader must already be positioned at [`DESCRIPTOR_OFFSET`]. Returns `Ok(None)` on EOF,
/// a non-ISO signature, a volume descriptor terminator, or when no PVD appears within the scan bound.
pub fn read_primary_descriptor(mut source: impl Read) -> io::Result<Option<PrimaryVolumeDescriptor>> {
    let mut sector = [0u8; BLOCK_BYTES];
    for _ in 0..MAX_DESCRIPTOR_SCAN {
        match source.read_exact(&mut sector) {
            Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
            result => result?,
        }
        if &sector[1..7] != STANDARD_IDENTIFIER || sector[0] == 255 {
            return Ok(None);
        }
        if sector[0] == 1 {
            return Ok(Some(PrimaryVolumeDescriptor { sector }));
        }
    }
    Ok(None)
}

/// Seek to [`DESCRIPTOR_OFFSET`] in an ISO image and read its Primary Volume Descriptor.
pub fn read_primary_descriptor_from_image(mut source: impl Read + Seek) -> io::Result<Option<PrimaryVolumeDescriptor>> {
    source.seek(SeekFrom::Start(DESCRIPTOR_OFFSET))?;
    read_primary_descriptor(source)
}

/// x86 BIOS and UEFI platform hints extracted from an El Torito boot catalog.
#[derive(Debug, Copy, Clone, Default, Eq, PartialEq)]
#[non_exhaustive]
pub struct BootModes {
    pub bios: bool,
    pub uefi: bool,
}

impl BootModes {
    /// Construct a `BootModes` value with explicit BIOS and UEFI flags.
    pub const fn new(bios: bool, uefi: bool) -> Self {
        Self { bios, uefi }
    }
}

/// Read the El Torito boot record at sector 17 and parse the first boot catalog sector.
///
/// Unsupported layouts, out-of-bounds catalog pointers, and truncated images return `Ok(None)`.
pub fn read_el_torito_boot_modes(mut source: impl Read + Seek, image_size: u64) -> io::Result<Option<BootModes>> {
    let block_u64 = BLOCK_BYTES as u64;
    let boot_record_offset = EL_TORITO_SECTOR * block_u64;
    if image_size < boot_record_offset + block_u64 {
        return Ok(None);
    }
    let mut block = [0u8; BLOCK_BYTES];
    source.seek(SeekFrom::Start(boot_record_offset))?;
    match source.read_exact(&mut block) {
        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        result => result?,
    }
    if !block.starts_with(EL_TORITO_SIGNATURE) || !block[30..39].iter().all(|&b| b == 0 || b == b' ') {
        return Ok(None);
    }
    let lba = u32::from_le_bytes([block[71], block[72], block[73], block[74]]);
    if lba < MIN_BOOT_LBA {
        return Ok(None);
    }
    let Some(catalog_offset) = u64::from(lba).checked_mul(block_u64) else {
        return Ok(None);
    };
    if catalog_offset.checked_add(block_u64).is_none_or(|end| end > image_size) {
        return Ok(None);
    }
    source.seek(SeekFrom::Start(catalog_offset))?;
    match source.read_exact(&mut block) {
        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        result => result?,
    }
    Ok(parse_el_torito_catalog(&block, image_size))
}

/// Parse the first 2048-byte sector of an El Torito boot catalog against `image_size`.
///
/// Returns `None` if the validation entry, checksum, section headers, or referenced boot image spans
/// are malformed or out of bounds.
pub fn parse_el_torito_catalog(block: &[u8; BLOCK_BYTES], image_size: u64) -> Option<BootModes> {
    let block_u64 = BLOCK_BYTES as u64;
    let mut entries = block.as_chunks::<32>().0.iter();
    let validation = entries.next()?;
    let checksum = validation.as_chunks::<2>().0.iter().fold(0u16, |acc, pair| acc.wrapping_add(u16::from_le_bytes(*pair)));
    if validation[0] != 1 || !validation.ends_with(&[0x55, 0xaa]) || checksum != 0 {
        return None;
    }
    let mut modes = BootModes::default();
    let mut record = |platform: u8, entry: &[u8; 32]| {
        if entry[0] == 0 {
            return Some(());
        }
        if entry[0] != 0x88 {
            return None;
        }
        let lba = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]);
        let sectors = u16::from_le_bytes([entry[6], entry[7]]).max(1);
        let start = u64::from(lba).checked_mul(block_u64)?;
        let span = u64::from(sectors).checked_mul(512)?;
        if lba < MIN_BOOT_LBA || start.checked_add(span).is_none_or(|end| end > image_size) {
            return None;
        }
        match platform {
            0 => modes.bios = true,
            0xef => modes.uefi = true,
            _ => {}
        }
        Some(())
    };
    record(validation[1], entries.next()?)?;
    let mut section = entries.next()?;
    if section != &[0u8; 32] {
        loop {
            let count = u16::from_le_bytes([section[2], section[3]]);
            if !matches!(section[0], 0x90 | 0x91) || count == 0 {
                return None;
            }
            for _ in 0..count {
                record(section[1], entries.next()?)?;
            }
            if section[0] == 0x91 {
                break;
            }
            section = entries.next()?;
        }
    }
    (modes.bios || modes.uefi).then_some(modes)
}

#[cfg(test)]
mod tests {
    use super::{
        BLOCK_BYTES, BootModes, DESCRIPTOR_OFFSET, parse_el_torito_catalog, read_el_torito_boot_modes, read_primary_descriptor,
        read_primary_descriptor_from_image,
    };
    use std::io::Cursor;

    fn sample_iso(label: &[u8], sectors: u32) -> Vec<u8> {
        let mut bytes = vec![0u8; (sectors as usize) * BLOCK_BYTES];
        let record = &mut bytes[DESCRIPTOR_OFFSET as usize..];
        record[..7].copy_from_slice(b"\x00CD001\x01");
        let pvd = &mut record[BLOCK_BYTES..];
        pvd[..7].copy_from_slice(b"\x01CD001\x01");
        let copy_len = label.len().min(32);
        pvd[40..40 + copy_len].copy_from_slice(&label[..copy_len]);
        pvd[80..84].copy_from_slice(&sectors.to_le_bytes());
        pvd[84..88].copy_from_slice(&sectors.to_be_bytes());
        pvd[128..130].copy_from_slice(&(BLOCK_BYTES as u16).to_le_bytes());
        pvd[130..132].copy_from_slice(&(BLOCK_BYTES as u16).to_be_bytes());
        bytes
    }

    fn bootable_catalog() -> [u8; BLOCK_BYTES] {
        let mut catalog = [0u8; BLOCK_BYTES];
        catalog[0] = 1;
        catalog[28..32].copy_from_slice(&[0xaa, 0x55, 0x55, 0xaa]);
        catalog[32] = 0x88;
        catalog[38] = 4;
        catalog[40] = 20;
        catalog
    }

    #[test]
    fn reads_primary_descriptor_label_and_volume_size() -> Result<(), Box<dyn std::error::Error>> {
        let mut iso = sample_iso(b"BOXCRAFT_TEST   ", 40);
        let pvd = read_primary_descriptor_from_image(Cursor::new(&iso))?.ok_or("missing PVD")?;
        assert_eq!(pvd.volume_id().as_deref(), Some("BOXCRAFT_TEST"));
        assert_eq!(pvd.volume_space_sectors(), Some(40));
        assert_eq!(pvd.logical_block_size(), Some(BLOCK_BYTES as u16));
        assert_eq!(pvd.volume_size_bytes(), Some(40 * BLOCK_BYTES as u64));

        // Mismatched big-endian sector count invalidates volume size.
        iso[DESCRIPTOR_OFFSET as usize + BLOCK_BYTES + 87] = 0;
        let bad = read_primary_descriptor(&iso[DESCRIPTOR_OFFSET as usize..])?.ok_or("missing PVD")?;
        assert_eq!(bad.volume_size_bytes(), None);

        // Non-ISO input returns None.
        assert_eq!(read_primary_descriptor(b"<html>not an iso</html>".as_slice())?, None);
        Ok(())
    }

    #[test]
    fn rejects_control_characters_in_volume_id() -> Result<(), Box<dyn std::error::Error>> {
        let iso = sample_iso(b"BAD\x07LABEL", 40);
        let pvd = read_primary_descriptor_from_image(Cursor::new(&iso))?.ok_or("missing PVD")?;
        assert_eq!(pvd.volume_id(), None);
        Ok(())
    }

    #[test]
    fn parses_bios_uefi_and_mixed_el_torito_catalogs() {
        let block_u64 = BLOCK_BYTES as u64;
        let mut data = bootable_catalog();
        assert_eq!(parse_el_torito_catalog(&data, 24 * block_u64), Some(BootModes::new(true, false)));
        data[64..68].copy_from_slice(&[0x91, 0xef, 1, 0]);
        data[96] = 0x88;
        data[104] = 21;
        assert_eq!(parse_el_torito_catalog(&data, 24 * block_u64), Some(BootModes::new(true, true)));
        data[32] = 0;
        assert_eq!(parse_el_torito_catalog(&data, 24 * block_u64), Some(BootModes::new(false, true)));
    }

    #[test]
    fn rejects_malformed_or_out_of_bounds_el_torito_catalogs() -> Result<(), Box<dyn std::error::Error>> {
        let block_u64 = BLOCK_BYTES as u64;
        for (byte, value) in [(0, 2), (12, 1), (30, 0), (32, 0), (40, 0), (40, 24), (38, 17), (64, 0x90)] {
            let mut data = bootable_catalog();
            data[byte] = value;
            assert_eq!(parse_el_torito_catalog(&data, 24 * block_u64), None);
        }
        let mut data = bootable_catalog();
        data[64..68].copy_from_slice(&[0x91, 0xef, 0xff, 0xff]);
        assert_eq!(parse_el_torito_catalog(&data, 24 * block_u64), None);

        let mut image = vec![0u8; 24 * BLOCK_BYTES];
        let record = 17 * BLOCK_BYTES;
        image[record..record + 30].copy_from_slice(b"\0CD001\x01EL TORITO SPECIFICATION");
        image[record + 71] = 19;
        image[19 * BLOCK_BYTES..20 * BLOCK_BYTES].copy_from_slice(&bootable_catalog());
        assert_eq!(read_el_torito_boot_modes(Cursor::new(&image), image.len() as u64)?, Some(BootModes::new(true, false)));

        image[record + 71..record + 75].fill(0xff);
        assert_eq!(read_el_torito_boot_modes(Cursor::new(&image), image.len() as u64)?, None);
        Ok(())
    }
}
