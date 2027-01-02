//! Parser for cold VMware `.vmx` machine settings and VMDK descriptor layout checks.
//!
//! Copyright (c) 2026 BoxCraft contributors.
//! Extracted from BoxCraft, licensed under MIT OR Apache-2.0.
//!
//! Based on the public `.vmx` key names; never opens referenced media paths on its own.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom};

/// Maximum `.vmx` descriptor size read by [`read_machine`] (1 MiB).
pub const MAX_VMX_BYTES: u64 = 1024 * 1024;

/// Guest firmware mode declared by a `.vmx` file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Firmware {
    Bios,
    Uefi,
}

/// Settings extracted from one cold single-disk `.vmx` file.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Machine {
    pub name: String,
    pub disk_file: String,
    pub cpus: u16,
    pub memory_mib: u32,
    pub firmware: Firmware,
}

/// Failure while parsing a `.vmx` file or checking a referenced VMDK layout.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("expected VMware .vmx settings as key = \"value\" lines")]
    InvalidSyntax,
    #[error("VMware settings exceed {limit} bytes")]
    TooLarge { limit: u64 },
    #[error("encrypted VMware machines cannot be imported")]
    Encrypted,
    #[error("VMware machine is suspended; resume and shut it down before importing")]
    Suspended,
    #[error("only x86-family VMware machines are supported")]
    UnsupportedArchitecture,
    #[error("VMware machine name is not valid UTF-8 or ASCII")]
    InvalidEncoding,
    #[error("unsupported VMware firmware type")]
    UnsupportedFirmware,
    #[error("raw and physical VMware disks are not supported")]
    RawDisk,
    #[error("expected a VMware machine with exactly one virtual disk")]
    DiskCount,
    #[error("VMware disk location must be a nearby filename without paths or URLs")]
    UnsafeDiskLocation,
    #[error("expected a VMware machine with a nearby .vmdk disk")]
    NonVmdkDisk,
    #[error("VMware disk depends on a parent disk")]
    DiskHasParent,
    #[error("VMware disk is split into multiple files")]
    SplitDisk,
    #[error("VMware disk is preallocated")]
    PreallocatedDisk,
    #[error("unsupported VMware disk layout; expected one growable .vmdk file")]
    UnsupportedDiskLayout,
    #[error(transparent)]
    Io(#[from] io::Error),
}

fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "COM\u{00B9}"
            | "COM\u{00B2}"
            | "COM\u{00B3}"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
            | "LPT\u{00B9}"
            | "LPT\u{00B2}"
            | "LPT\u{00B3}"
    )
}

fn is_safe_local_filename(name: &str) -> bool {
    !(name.is_empty()
        || name.len() > 255
        || name.starts_with('.')
        || name.starts_with('-')
        || name.ends_with('.')
        || name.chars().next().is_some_and(char::is_whitespace)
        || name.chars().last().is_some_and(char::is_whitespace)
        || is_windows_reserved_name(name)
        || name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '%' | '*' | '?' | '"' | '<' | '>' | '|')))
}

/// Unescape a `.vmx` value string where ASCII bytes may be encoded as `|XX`.
pub fn unescape(value: &str) -> Result<String, Error> {
    let mut out = String::new();
    let mut rest = value;
    while let Some(at) = rest.find('|') {
        out.push_str(&rest[..at]);
        let code = rest.get(at + 1..at + 3).and_then(|hex| u8::from_str_radix(hex, 16).ok()).filter(u8::is_ascii);
        out.push(char::from(code.ok_or(Error::InvalidSyntax)?));
        rest = &rest[at + 3..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Parse `.vmx` `key = "value"` lines into lowercased keys with unescaped values.
///
/// Rejects malformed lines, unclosed quotes, embedded quotes, and duplicate keys.
pub fn parse_raw(text: &str) -> Result<HashMap<String, String>, Error> {
    let mut keys = HashMap::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')) {
        let (key, value) = line.split_once('=').ok_or(Error::InvalidSyntax)?;
        let value = value.trim();
        let value = match value.strip_prefix('"') {
            Some(quoted) => quoted.strip_suffix('"').ok_or(Error::InvalidSyntax)?,
            None => value,
        };
        let key = key.trim().to_ascii_lowercase();
        if key.is_empty() || value.contains('"') || keys.insert(key, unescape(value)?).is_some() {
            return Err(Error::InvalidSyntax);
        }
    }
    Ok(keys)
}

/// Read the settings of one cold single-disk VMware `.vmx` machine without opening any media.
pub fn read_machine(input: impl Read) -> Result<Machine, Error> {
    let mut bytes = Vec::new();
    input.take(MAX_VMX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_VMX_BYTES {
        return Err(Error::TooLarge { limit: MAX_VMX_BYTES });
    }
    // A legacy code page decodes with replacement marks; only the values used below must be clean.
    let text = String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes));
    let keys = parse_raw(&text)?;
    let get = |key: &str| keys.get(key).map(String::as_str).filter(|value| !value.is_empty());
    let on = |key: &str| get(key).is_some_and(|value| value.eq_ignore_ascii_case("true"));
    if keys.keys().any(|key| key.starts_with("encryption.")) || on("vtpm.present") {
        return Err(Error::Encrypted);
    }
    if get("checkpoint.vmstate").is_some() {
        return Err(Error::Suspended);
    }
    if get("guestos").is_some_and(|os| os.to_ascii_lowercase().starts_with("arm")) {
        return Err(Error::UnsupportedArchitecture);
    }
    let utf8 = get(".encoding").is_none_or(|name| name.eq_ignore_ascii_case("utf-8") || name.eq_ignore_ascii_case("utf8"));
    let name = get("displayname").map(str::trim).filter(|name| !name.is_empty()).ok_or(Error::InvalidSyntax)?;
    if name.contains('\u{fffd}') || (!utf8 && !name.is_ascii()) {
        return Err(Error::InvalidEncoding);
    }
    let cpus = get("numvcpus").unwrap_or("1").parse::<u16>().ok().filter(|n| (1..=1024).contains(n)).ok_or(Error::InvalidSyntax)?;
    let memory_mib = get("memsize").and_then(|s| s.parse::<u32>().ok()).filter(|n| (4..=16_777_216).contains(n)).ok_or(Error::InvalidSyntax)?;
    let firmware = match get("firmware").map(str::to_ascii_lowercase).as_deref() {
        None | Some("bios") => Firmware::Bios,
        Some("efi") => Firmware::Uefi,
        _ => return Err(Error::UnsupportedFirmware),
    };
    let mut file = None;
    for (key, _) in keys.iter().filter(|(key, value)| key.ends_with(".present") && value.eq_ignore_ascii_case("true")) {
        let slot = key.trim_end_matches(".present");
        if !["scsi", "sata", "nvme", "ide"].iter().any(|bus| slot.starts_with(bus)) || !slot.contains(':') {
            continue;
        }
        let kind = get(&format!("{slot}.devicetype")).unwrap_or("disk").to_ascii_lowercase();
        if kind.contains("cdrom") {
            continue;
        }
        if kind == "rawdisk" {
            return Err(Error::RawDisk);
        }
        if file.replace(get(&format!("{slot}.filename")).ok_or(Error::InvalidSyntax)?).is_some() {
            return Err(Error::DiskCount);
        }
    }
    let file = file.ok_or(Error::DiskCount)?;
    if file.contains('\u{fffd}') || (!utf8 && !file.is_ascii()) {
        return Err(Error::InvalidEncoding);
    }
    if !is_safe_local_filename(file) {
        return Err(Error::UnsafeDiskLocation);
    }
    if !file.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("vmdk")) {
        return Err(Error::NonVmdkDisk);
    }
    Ok(Machine { name: name.to_owned(), disk_file: file.to_owned(), cpus, memory_mib, firmware })
}

/// Inspect a VMDK header or text descriptor to classify unsupported layouts before full decoding.
pub fn check_vmdk_layout(mut disk: impl Read + Seek) -> Result<(), Error> {
    const MAX_TEXT_DESCRIPTOR: usize = 64 * 1024;
    let mut head = Vec::new();
    disk.by_ref().take((MAX_TEXT_DESCRIPTOR + 1) as u64).read_to_end(&mut head)?;
    let text = if head.starts_with(b"KDMV") {
        let field = |at: usize| {
            let slice = head.get(at..at + 8)?;
            let arr: [u8; 8] = slice.try_into().ok()?;
            Some(u64::from_le_bytes(arr))
        };
        let (Some(offset), Some(size)) = (field(28), field(36)) else {
            return Err(Error::UnsupportedDiskLayout);
        };
        if size == 0 || size > 128 {
            return Err(Error::UnsupportedDiskLayout);
        }
        let mut text = Vec::new();
        disk.seek(SeekFrom::Start(offset.checked_mul(512).ok_or(Error::UnsupportedDiskLayout)?))?;
        disk.take(size * 512).read_to_end(&mut text)?;
        text
    } else if head.starts_with(b"# Disk DescriptorFile") {
        if head.len() > MAX_TEXT_DESCRIPTOR {
            return Err(Error::UnsupportedDiskLayout);
        }
        head
    } else {
        return Err(Error::UnsupportedDiskLayout);
    };
    let text = String::from_utf8_lossy(&text);
    let value = |key: &str| {
        text.lines().find_map(|line| {
            let (name, value) = line.split_once('=')?;
            (name.trim() == key).then(|| value.trim().trim_matches('"').to_owned())
        })
    };
    if value("parentCID").is_some_and(|cid| !cid.eq_ignore_ascii_case("ffffffff")) || value("parentFileNameHint").is_some() {
        return Err(Error::DiskHasParent);
    }
    match value("createType").as_deref() {
        Some("monolithicSparse" | "streamOptimized") => Ok(()),
        Some("twoGbMaxExtentSparse") => Err(Error::SplitDisk),
        Some("monolithicFlat" | "twoGbMaxExtentFlat") => Err(Error::PreallocatedDisk),
        Some("fullDevice" | "partitionedDevice") => Err(Error::RawDisk),
        _ => Err(Error::UnsupportedDiskLayout),
    }
}

#[cfg(test)]
mod tests {
    use super::{Error, Firmware, MAX_VMX_BYTES, check_vmdk_layout, read_machine, unescape};
    use proptest::collection::vec;
    use proptest::prelude::{any, prop_assert_eq, proptest};
    use std::io::Cursor;

    const SAMPLE: &str = "\
.encoding = \"UTF-8\"
# Synthetic fixture written by hand from the public VMware key names; not written by a VMware product.
config.version = \"8\"
virtualHW.version = \"21\"
displayName = \"Lab |22VM|22 |231\"
annotation = \"Synthetic\"
guestOS = \"other-64\"
firmware = \"efi\"
numvcpus = \"2\"
cpuid.coresPerSocket = \"1\"
memsize = \"2048\"
scsi0.present = \"TRUE\"
scsi0.virtualDev = \"lsilogic\"
scsi0:0.present = \"TRUE\"
scsi0:0.fileName = \"Lab Disk.vmdk\"
ide1:0.present = \"TRUE\"
ide1:0.deviceType = \"cdrom-image\"
ide1:0.fileName = \"/isos/installer.iso\"
ethernet0.present = \"TRUE\"
ethernet0.connectionType = \"nat\"
floppy0.present = \"FALSE\"
";

    proptest! {
        #![proptest_config(craft_testkit::prop::config(256))]

        #[test]
        fn an_escaped_value_unescapes_to_itself(chars in vec((any::<char>(), any::<bool>(), any::<bool>()), 0..40)) {
            let mut escaped = String::new();
            for &(c, escape, upper) in &chars {
                if c == '|' || (escape && c.is_ascii()) {
                    let code = c as u8;
                    escaped.push_str(&if upper { format!("|{code:02X}") } else { format!("|{code:02x}") });
                } else {
                    escaped.push(c);
                }
            }
            let original: String = chars.iter().map(|&(c, _, _)| c).collect();
            prop_assert_eq!(unescape(&escaped).unwrap(), original);
        }
    }

    #[test]
    fn reads_name_cpus_memory_firmware_and_the_one_disk() {
        let vm = read_machine(SAMPLE.as_bytes()).unwrap();
        assert_eq!(
            (vm.name.as_str(), vm.disk_file.as_str(), vm.cpus, vm.memory_mib, vm.firmware),
            ("Lab \"VM\" #1", "Lab Disk.vmdk", 2, 2048, Firmware::Uefi)
        );
        let plain = SAMPLE
            .replace("\r\n", "\n")
            .replace("firmware = \"efi\"\n", "")
            .replace("numvcpus = \"2\"\n", "")
            .replace("memsize = \"2048\"", "MemSize = 1024")
            .replace('\n', "\r\n");
        let vm = read_machine(format!("\u{feff}{plain}").as_bytes()).unwrap();
        assert_eq!((vm.cpus, vm.memory_mib, vm.firmware), (1, 1024, Firmware::Bios));
    }

    #[test]
    fn reads_utf8_names_and_refuses_names_in_a_legacy_code_page() {
        let named = SAMPLE.replace("Lab |22VM|22 |231", "Büro");
        assert_eq!(read_machine(named.as_bytes()).unwrap().name, "Büro");
        let legacy = named.replace("UTF-8", "windows-1252");
        assert!(matches!(read_machine(legacy.as_bytes()), Err(Error::InvalidEncoding)));
        let mut latin = SAMPLE.replace("Lab |22VM|22 |231", "B\u{1}ro").into_bytes();
        let at = latin.iter().position(|&b| b == 1).unwrap();
        latin[at] = 0xfc;
        assert!(matches!(read_machine(latin.as_slice()), Err(Error::InvalidEncoding)));
        let mut note = legacy.replace("Büro", "Office").replace("Synthetic", "Synth\u{1}tic").into_bytes();
        let at = note.iter().position(|&b| b == 1).unwrap();
        note[at] = 0xe9;
        assert_eq!(read_machine(note.as_slice()).unwrap().name, "Office");
    }

    #[test]
    fn refuses_each_unsupported_machine_with_its_typed_error() {
        assert!(matches!(
            read_machine(SAMPLE.replacen("memsize", "checkpoint.vmState = \"Lab.vmss\"\nmemsize", 1).as_bytes()),
            Err(Error::Suspended)
        ));
        assert!(matches!(
            read_machine(SAMPLE.replacen("memsize", "encryption.keySafe = \"vmware:key/list/x\"\nmemsize", 1).as_bytes()),
            Err(Error::Encrypted)
        ));
        assert!(matches!(read_machine(SAMPLE.replacen("memsize", "vtpm.present = \"TRUE\"\nmemsize", 1).as_bytes()), Err(Error::Encrypted)));
        assert!(matches!(
            read_machine(SAMPLE.replacen("memsize", "nvme0:0.present = \"TRUE\"\nnvme0:0.fileName = \"Second.vmdk\"\nmemsize", 1).as_bytes()),
            Err(Error::DiskCount)
        ));
        assert!(matches!(
            read_machine(SAMPLE.replacen("scsi0:0.present = \"TRUE\"", "scsi0:0.present = \"FALSE\"", 1).as_bytes()),
            Err(Error::DiskCount)
        ));
        assert!(matches!(read_machine(SAMPLE.replacen("memsize", "scsi0:0.deviceType = \"rawDisk\"\nmemsize", 1).as_bytes()), Err(Error::RawDisk)));
        for bad_path in ["../Lab Disk.vmdk", "/vmfs/volumes/x/Lab Disk.vmdk", "C:\\VMs\\Lab Disk.vmdk", "COM\u{00B9}.vmdk"] {
            assert!(matches!(read_machine(SAMPLE.replacen("Lab Disk.vmdk", bad_path, 1).as_bytes()), Err(Error::UnsafeDiskLocation)));
        }
        let mut invalid_utf8_disk = SAMPLE.as_bytes().to_vec();
        let needle = b"Lab Disk.vmdk";
        let at = invalid_utf8_disk.windows(needle.len()).position(|w| w == needle).unwrap();
        invalid_utf8_disk[at] = 0xfc;
        assert!(matches!(read_machine(invalid_utf8_disk.as_slice()), Err(Error::InvalidEncoding)));
        assert!(matches!(read_machine(SAMPLE.replacen("Lab Disk.vmdk", "Lab Disk.vdi", 1).as_bytes()), Err(Error::NonVmdkDisk)));
        assert!(matches!(
            read_machine(SAMPLE.replacen("firmware = \"efi\"", "firmware = \"coreboot\"", 1).as_bytes()),
            Err(Error::UnsupportedFirmware)
        ));
        assert!(matches!(read_machine(SAMPLE.replacen("other-64", "arm-other-64", 1).as_bytes()), Err(Error::UnsupportedArchitecture)));
        for (before, after) in
            [("memsize = \"2048\"", "memsize = \"lots\""), ("memsize", "displayName = \"Twice\"\nmemsize"), ("\"TRUE\"", "\"TRUE"), ("|231", "|ZZ")]
        {
            assert!(matches!(read_machine(SAMPLE.replacen(before, after, 1).as_bytes()), Err(Error::InvalidSyntax)));
        }
        assert!(matches!(read_machine(vec![b'#'; MAX_VMX_BYTES as usize + 1].as_slice()), Err(Error::TooLarge { .. })));
    }

    fn sparse(descriptor: &str) -> Cursor<Vec<u8>> {
        let mut data = vec![0; 3 * 512];
        data[..4].copy_from_slice(b"KDMV");
        data[28..36].copy_from_slice(&1_u64.to_le_bytes());
        data[36..44].copy_from_slice(&2_u64.to_le_bytes());
        data[512..512 + descriptor.len()].copy_from_slice(descriptor.as_bytes());
        Cursor::new(data)
    }

    #[test]
    fn classifies_vmdk_layouts() {
        let text = |kind: &str, parent: &str| format!("# Disk DescriptorFile\nversion=1\nCID=fffffffe\nparentCID={parent}\ncreateType=\"{kind}\"\n");
        for kind in ["monolithicSparse", "streamOptimized"] {
            check_vmdk_layout(sparse(&text(kind, "ffffffff"))).unwrap();
        }
        assert!(matches!(check_vmdk_layout(sparse(&text("monolithicSparse", "1234abcd"))), Err(Error::DiskHasParent)));
        let hint = text("monolithicSparse", "ffffffff") + "parentFileNameHint=\"Base.vmdk\"\n";
        assert!(matches!(check_vmdk_layout(sparse(&hint)), Err(Error::DiskHasParent)));
        assert!(matches!(check_vmdk_layout(Cursor::new(text("twoGbMaxExtentSparse", "ffffffff").into_bytes())), Err(Error::SplitDisk)));
        for kind in ["monolithicFlat", "twoGbMaxExtentFlat"] {
            assert!(matches!(check_vmdk_layout(Cursor::new(text(kind, "ffffffff").into_bytes())), Err(Error::PreallocatedDisk)));
        }
        for kind in ["fullDevice", "partitionedDevice"] {
            assert!(matches!(check_vmdk_layout(Cursor::new(text(kind, "ffffffff").into_bytes())), Err(Error::RawDisk)));
        }
        assert!(matches!(check_vmdk_layout(Cursor::new(text("vmfs", "ffffffff").into_bytes())), Err(Error::UnsupportedDiskLayout)));
        assert!(matches!(check_vmdk_layout(Cursor::new(vec![0; 4096])), Err(Error::UnsupportedDiskLayout)));
        let mut oversized = sparse(&text("monolithicSparse", "ffffffff"));
        oversized.get_mut()[36..44].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(matches!(check_vmdk_layout(oversized), Err(Error::UnsupportedDiskLayout)));

        // Text descriptors longer than 64 KiB must be rejected instead of silently ignoring trailing parentCID.
        let mut huge_text = String::from("# Disk DescriptorFile\ncreateType=\"monolithicSparse\"\n");
        huge_text.push_str(&format!("# {}\nparentCID=1234abcd\n", "x".repeat(65 * 1024)));
        assert!(matches!(check_vmdk_layout(Cursor::new(huge_text.into_bytes())), Err(Error::UnsupportedDiskLayout)));
    }
}
