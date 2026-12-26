//! Parser for cold libvirt QEMU/KVM domain XML definitions (<https://libvirt.org/formatdomain.html>).
//!
//! Copyright (c) 2026 BoxCraft contributors.
//! Extracted from BoxCraft, licensed under MIT OR Apache-2.0.
//!
//! Reads metadata and validated local disk references without opening disks, resolving external
//! entities, URLs, or block devices.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use craft_xml::{Doctype, El, Limits, Options};
use std::collections::HashSet;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

/// Maximum domain XML input size read by [`read_domain`] (1 MiB).
pub const MAX_XML_BYTES: usize = 1024 * 1024;

/// Maximum local disks accepted in a single domain definition.
pub const MAX_DISKS: usize = 4;

/// Guest CPU architecture declared by a libvirt domain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Architecture {
    X86,
    X86_64,
    Aarch64,
}

/// Guest firmware mode inferred from `<os>` attributes, `<loader>`, and `<nvram>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Firmware {
    Bios,
    Uefi,
}

/// Supported local virtual disk formats referenced by a libvirt domain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DiskFormat {
    Raw,
    Qcow2,
    Vdi,
    Vhd,
    Vmdk,
}

impl DiskFormat {
    /// Short lowercase identifier for the format.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Qcow2 => "qcow2",
            Self::Vdi => "vdi",
            Self::Vhd => "vhd",
            Self::Vmdk => "vmdk",
        }
    }

    fn from_driver(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "raw" => Some(Self::Raw),
            "qcow2" => Some(Self::Qcow2),
            "vdi" => Some(Self::Vdi),
            "vpc" | "vhd" => Some(Self::Vhd),
            "vmdk" => Some(Self::Vmdk),
            _ => None,
        }
    }

    fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        match ext.to_ascii_lowercase().as_str() {
            "raw" | "img" => Some(Self::Raw),
            "qcow2" => Some(Self::Qcow2),
            "vdi" => Some(Self::Vdi),
            "vhd" => Some(Self::Vhd),
            "vmdk" => Some(Self::Vmdk),
            _ => None,
        }
    }
}

/// One validated local file-backed disk entry from `<devices><disk>`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DiskSpec {
    pub path: PathBuf,
    pub format: DiskFormat,
}

/// Parsed cold libvirt QEMU/KVM domain settings and ordered local disks.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Domain {
    pub name: String,
    pub architecture: Option<Architecture>,
    pub cpus: u16,
    pub memory_mib: u32,
    pub firmware: Firmware,
    pub disks: Vec<DiskSpec>,
}

/// Failure while parsing or validating a libvirt domain XML document.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("expected a cold libvirt QEMU/KVM domain XML with 1 to 4 local file disks")]
    Malformed,
    #[error("libvirt domain XML exceeds {limit} bytes")]
    TooLarge { limit: usize },
    #[error("invalid libvirt domain XML: {0}")]
    Xml(String),
    #[error("only libvirt QEMU/KVM domain XML files (<domain type='kvm|qemu'>) are supported")]
    UnsupportedHypervisor,
    #[error("only HVM libvirt domains are supported")]
    UnsupportedOsType,
    #[error("unsupported libvirt guest architecture")]
    UnsupportedArchitecture,
    #[error("an Arm64 machine needs UEFI firmware")]
    Arm64RequiresUefi,
    #[error("unsupported memory unit in libvirt domain XML")]
    UnsupportedMemoryUnit,
    #[error("libvirt disk source path is invalid")]
    InvalidDiskPath,
    #[error("network share and device paths are not supported in libvirt domain XML")]
    NetworkOrDevicePath,
    #[error("libvirt disk source must be an absolute local path without '..'")]
    RelativeOrParentPath,
    #[error("physical or LUN libvirt disks are not supported")]
    UnsupportedDeviceKind,
    #[error("only local file-backed libvirt disks are supported")]
    NonFileDisk,
    #[error("encrypted libvirt disks are not supported")]
    EncryptedDisk,
    #[error("libvirt disks with backing files are not supported")]
    BackingStoreUnsupported,
    #[error("libvirt disks with external data stores are not supported")]
    ExternalDataStoreUnsupported,
    #[error("invalid disk boot order in libvirt domain XML")]
    InvalidBootOrder,
    #[error("duplicate disk boot order in libvirt domain XML")]
    DuplicateBootOrder,
    #[error("multiple libvirt disk entries reference the same file")]
    DuplicateDiskPath,
    #[error("unsupported libvirt disk driver format")]
    UnsupportedDriverFormat,
    #[error("unsupported libvirt disk format")]
    UnsupportedDiskFormat,
    #[error("libvirt domain exceeds maximum of {max} local disks")]
    TooManyDisks { max: usize },
    #[error("libvirt domain XML must contain at least one local disk")]
    NoDisks,
    #[error(transparent)]
    Io(#[from] io::Error),
}

fn clean_label(text: &str) -> Option<String> {
    let trimmed = text.trim();
    (!trimmed.is_empty() && trimmed.chars().count() <= 80 && !trimmed.chars().any(char::is_control)).then(|| trimmed.to_owned())
}

fn parse_memory_mib(node: &El) -> Result<u32, Error> {
    let raw = node.text().trim().parse::<u64>().map_err(|_| Error::Malformed)?;
    if raw == 0 {
        return Err(Error::Malformed);
    }
    let unit = node.attr("unit").unwrap_or("KiB");
    let mib = match unit.to_ascii_lowercase().as_str() {
        "b" | "bytes" => raw.div_ceil(1024 * 1024),
        "k" | "kib" => raw.div_ceil(1024),
        "kb" => raw.checked_mul(1000).ok_or(Error::Malformed)?.div_ceil(1024 * 1024),
        "m" | "mib" => raw,
        "mb" => raw.checked_mul(1_000_000).ok_or(Error::Malformed)?.div_ceil(1024 * 1024),
        "g" | "gib" => raw.checked_mul(1024).ok_or(Error::Malformed)?,
        "gb" => raw.checked_mul(1_000_000_000).ok_or(Error::Malformed)?.div_ceil(1024 * 1024),
        "t" | "tib" => raw.checked_mul(1024 * 1024).ok_or(Error::Malformed)?,
        "tb" => raw.checked_mul(1_000_000_000_000).ok_or(Error::Malformed)?.div_ceil(1024 * 1024),
        _ => return Err(Error::UnsupportedMemoryUnit),
    };
    u32::try_from(mib).ok().filter(|n| (4..=16_777_216).contains(n)).ok_or(Error::Malformed)
}

fn parse_vcpus(xml: &El) -> Result<u16, Error> {
    let Some(node) = xml.child("vcpu") else { return Ok(1) };
    let max = node.text().trim().parse::<u16>().ok().filter(|n| (1..=1024).contains(n)).ok_or(Error::Malformed)?;
    match node.attr("current") {
        Some(raw) => raw.trim().parse::<u16>().ok().filter(|n| (1..=max).contains(n)).ok_or(Error::Malformed),
        None => Ok(max),
    }
}

fn validate_local_disk_path(raw: &str) -> Result<PathBuf, Error> {
    if raw.is_empty() || raw.len() > 4096 || raw.chars().any(char::is_control) {
        return Err(Error::InvalidDiskPath);
    }
    if raw.starts_with("\\\\") || raw.starts_with("//") {
        return Err(Error::NetworkOrDevicePath);
    }
    if raw.split(['/', '\\']).any(|part| part == "..") {
        return Err(Error::RelativeOrParentPath);
    }
    let path = PathBuf::from(raw);
    if path.components().any(|c| match c {
        Component::Prefix(prefix) => {
            matches!(prefix.kind(), std::path::Prefix::UNC(..) | std::path::Prefix::VerbatimUNC(..) | std::path::Prefix::DeviceNS(..))
        }
        _ => false,
    }) {
        return Err(Error::NetworkOrDevicePath);
    }
    let is_abs = path.is_absolute() || raw.starts_with('/');
    if !is_abs || path.components().any(|c| matches!(c, Component::ParentDir)) || path.file_name().is_none() {
        return Err(Error::RelativeOrParentPath);
    }
    Ok(path)
}

fn parse_firmware(os: &El) -> Firmware {
    if os.attr("firmware").is_some_and(|v| v.eq_ignore_ascii_case("efi")) || os.child("nvram").is_some() {
        return Firmware::Uefi;
    }
    if let Some(loader) = os.child("loader") {
        let lower = loader.text().to_ascii_lowercase();
        if loader.attr("type").is_some_and(|t| t.eq_ignore_ascii_case("pflash"))
            || lower.contains("ovmf")
            || lower.contains("aavmf")
            || lower.contains("efi")
        {
            return Firmware::Uefi;
        }
    }
    Firmware::Bios
}

fn parse_disks(devices: &El) -> Result<Vec<DiskSpec>, Error> {
    let mut disks: Vec<(Option<u32>, usize, DiskSpec)> = Vec::new();
    let mut seen_paths = HashSet::new();
    let mut seen_boot_orders = HashSet::new();

    for disk in devices.children("disk") {
        let device = disk.attr("device").unwrap_or("disk");
        if device.eq_ignore_ascii_case("cdrom") || device.eq_ignore_ascii_case("floppy") {
            continue;
        }
        if !device.eq_ignore_ascii_case("disk") {
            return Err(Error::UnsupportedDeviceKind);
        }
        if !disk.attr("type").is_some_and(|t| t.eq_ignore_ascii_case("file")) {
            return Err(Error::NonFileDisk);
        }
        if disk.child("encryption").is_some() {
            return Err(Error::EncryptedDisk);
        }
        if disk.children("backingStore").any(|b| b.child("source").is_some()) {
            return Err(Error::BackingStoreUnsupported);
        }
        let boot_order = match disk.child("boot") {
            Some(boot) => {
                let order = boot.attr("order").and_then(|v| v.trim().parse::<u32>().ok()).filter(|&n| n >= 1).ok_or(Error::InvalidBootOrder)?;
                if !seen_boot_orders.insert(order) {
                    return Err(Error::DuplicateBootOrder);
                }
                Some(order)
            }
            None => None,
        };
        let source = disk.child("source").ok_or(Error::Malformed)?;
        if source.child("encryption").is_some() {
            return Err(Error::EncryptedDisk);
        }
        if source.child("dataStore").is_some() || disk.child("dataStore").is_some() {
            return Err(Error::ExternalDataStoreUnsupported);
        }
        if source.attr("fdgroup").is_some() {
            return Err(Error::NonFileDisk);
        }
        let raw_file = source.attr("file").ok_or(Error::NonFileDisk)?;
        let path = validate_local_disk_path(raw_file)?;
        if !seen_paths.insert(path.clone()) {
            return Err(Error::DuplicateDiskPath);
        }
        let format = match disk.child("driver").and_then(|d| d.attr("type")) {
            Some(driver_type) => DiskFormat::from_driver(driver_type).ok_or(Error::UnsupportedDriverFormat)?,
            None => DiskFormat::from_path(&path).ok_or(Error::UnsupportedDiskFormat)?,
        };
        if disks.len() >= MAX_DISKS {
            return Err(Error::TooManyDisks { max: MAX_DISKS });
        }
        let index = disks.len();
        disks.push((boot_order, index, DiskSpec { path, format }));
    }
    if disks.is_empty() {
        return Err(Error::NoDisks);
    }
    disks.sort_by_key(|(boot_order, index, _)| (boot_order.is_none(), boot_order.unwrap_or(u32::MAX), *index));
    Ok(disks.into_iter().map(|(_, _, spec)| spec).collect())
}

/// Parse one cold libvirt QEMU/KVM domain XML document without touching referenced files.
pub fn read_domain(input: impl Read) -> Result<Domain, Error> {
    let mut bytes = Vec::new();
    input.take((MAX_XML_BYTES + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_XML_BYTES {
        return Err(Error::TooLarge { limit: MAX_XML_BYTES });
    }
    let mut options = Options::default().strict().with_limits(Limits {
        max_input: MAX_XML_BYTES,
        max_depth: 64,
        max_nodes: 20_000,
        max_elements: 10_000,
        max_attrs: 128,
        max_attrs_total: 20_000,
    });
    options.doctype = Doctype::Reject;
    let xml = options.parse(&bytes).map_err(|error| Error::Xml(error.to_string()))?;
    if !xml.is("domain") {
        return Err(Error::Malformed);
    }
    match xml.attr("type") {
        Some(kind) if kind.eq_ignore_ascii_case("kvm") || kind.eq_ignore_ascii_case("qemu") => {}
        _ => return Err(Error::UnsupportedHypervisor),
    }

    let name = xml
        .child_text("title")
        .as_deref()
        .and_then(clean_label)
        .or_else(|| xml.child_text("name").as_deref().and_then(clean_label))
        .ok_or(Error::Malformed)?;

    let cpus = parse_vcpus(&xml)?;
    let memory_mib = xml.child("memory").ok_or(Error::Malformed).and_then(parse_memory_mib)?;

    let os = xml.child("os").ok_or(Error::Malformed)?;
    let os_type = os.child("type").ok_or(Error::Malformed)?;
    if !os_type.text().trim().eq_ignore_ascii_case("hvm") {
        return Err(Error::UnsupportedOsType);
    }
    let architecture = match os_type.attr("arch") {
        Some("x86_64") => Some(Architecture::X86_64),
        Some("i686" | "i386") => Some(Architecture::X86),
        Some("aarch64") => Some(Architecture::Aarch64),
        None => None,
        Some(_) => return Err(Error::UnsupportedArchitecture),
    };
    let firmware = parse_firmware(os);
    if architecture == Some(Architecture::Aarch64) && firmware != Firmware::Uefi {
        return Err(Error::Arm64RequiresUefi);
    }

    let devices = xml.child("devices").ok_or(Error::Malformed)?;
    let disks = parse_disks(devices)?;

    Ok(Domain { name, architecture, cpus, memory_mib, firmware, disks })
}

#[cfg(test)]
mod tests {
    use super::{Architecture, DiskFormat, DiskSpec, Error, Firmware, read_domain};
    use std::io::Cursor;
    use std::path::PathBuf;

    const GNOME_BOXES_XML: &str = r#"<domain type='kvm'>
  <name>fedora42</name>
  <title>Fedora 42 Workstation</title>
  <memory unit='KiB'>4194304</memory>
  <vcpu placement='static'>4</vcpu>
  <os>
    <type arch='x86_64' machine='pc-q35-8.2'>hvm</type>
    <loader readonly='yes' type='pflash'>/usr/share/edk2/ovmf/OVMF_CODE.fd</loader>
    <nvram>/home/user/.config/libvirt/qemu/nvram/fedora42_VARS.fd</nvram>
  </os>
  <devices>
    <disk type='file' device='disk'>
      <driver name='qemu' type='qcow2'/>
      <source file='/home/user/.local/share/gnome-boxes/images/fedora42'/>
      <target dev='vda' bus='virtio'/>
    </disk>
    <disk type='file' device='cdrom'>
      <driver name='qemu' type='raw'/>
      <source file='/home/user/Downloads/fedora.iso'/>
      <readonly/>
    </disk>
    <tpm model='tpm-crb'/>
  </devices>
</domain>"#;

    #[test]
    fn parses_gnome_boxes_and_virt_manager_domain_xml() {
        let vm = read_domain(Cursor::new(GNOME_BOXES_XML)).unwrap();
        assert_eq!(vm.name, "Fedora 42 Workstation");
        assert_eq!(vm.cpus, 4);
        assert_eq!(vm.memory_mib, 4096);
        assert_eq!(vm.architecture, Some(Architecture::X86_64));
        assert_eq!(vm.firmware, Firmware::Uefi);
        assert_eq!(
            vm.disks,
            vec![DiskSpec { path: PathBuf::from("/home/user/.local/share/gnome-boxes/images/fedora42"), format: DiskFormat::Qcow2 }]
        );

        let bios_xml = r#"<domain type='qemu'>
          <name>Legacy</name>
          <memory unit='GiB'>2</memory>
          <vcpu>2</vcpu>
          <os><type arch='i686'>hvm</type></os>
          <devices>
            <disk type='file' device='disk'>
              <source file='/tmp/legacy.vdi'/>
            </disk>
          </devices>
        </domain>"#;
        let bios = read_domain(Cursor::new(bios_xml)).unwrap();
        assert_eq!(bios.name, "Legacy");
        assert_eq!(bios.architecture, Some(Architecture::X86));
        assert_eq!(bios.firmware, Firmware::Bios);
        assert_eq!(bios.memory_mib, 2048);
        assert_eq!(bios.disks[0].format, DiskFormat::Vdi);
    }

    #[test]
    fn rejects_dtd_non_kvm_encrypted_backed_block_relative_and_oversized_disks() {
        assert!(matches!(read_domain(Cursor::new(format!("<!DOCTYPE domain []>{GNOME_BOXES_XML}"))), Err(Error::Xml(_))));
        assert!(matches!(read_domain(Cursor::new(GNOME_BOXES_XML.replace("type='kvm'", "type='lxc'"))), Err(Error::UnsupportedHypervisor)));
        assert!(matches!(
            read_domain(Cursor::new(GNOME_BOXES_XML.replace("<target dev='vda' bus='virtio'/>", "<encryption format='luks'/>"))),
            Err(Error::EncryptedDisk)
        ));
        assert!(matches!(
            read_domain(Cursor::new(
                GNOME_BOXES_XML
                    .replace("<target dev='vda' bus='virtio'/>", "<backingStore type='file'><source file='/tmp/base.qcow2'/></backingStore>")
            )),
            Err(Error::BackingStoreUnsupported)
        ));
        assert!(matches!(
            read_domain(Cursor::new(GNOME_BOXES_XML.replace("type='file' device='disk'", "type='block' device='disk'"))),
            Err(Error::NonFileDisk)
        ));
        assert!(matches!(
            read_domain(Cursor::new(GNOME_BOXES_XML.replace("/home/user/.local/share/gnome-boxes/images/fedora42", "/home/user/../etc/passwd"))),
            Err(Error::RelativeOrParentPath)
        ));
        assert!(matches!(read_domain(Cursor::new(GNOME_BOXES_XML.replace("arch='x86_64'", "arch='ppc64'"))), Err(Error::UnsupportedArchitecture)));
        assert!(matches!(read_domain(Cursor::new(GNOME_BOXES_XML.replace("type='qcow2'", "type='qed'"))), Err(Error::UnsupportedDriverFormat)));
        assert!(matches!(read_domain(Cursor::new(GNOME_BOXES_XML.replace(">hvm<", ">linux<"))), Err(Error::UnsupportedOsType)));
        assert!(matches!(read_domain(Cursor::new(GNOME_BOXES_XML.replace("device='disk'", "device='lun'"))), Err(Error::UnsupportedDeviceKind)));
        assert!(matches!(read_domain(Cursor::new(GNOME_BOXES_XML.replace("unit='KiB'", "unit='bogus'"))), Err(Error::UnsupportedMemoryUnit)));
        assert!(matches!(read_domain(Cursor::new("<notdomain/>")), Err(Error::Malformed)));
        assert!(matches!(
            read_domain(Cursor::new(GNOME_BOXES_XML.replace("/home/user/.local/share/gnome-boxes/images/fedora42", "relative/disk.qcow2"))),
            Err(Error::RelativeOrParentPath)
        ));
    }

    #[test]
    fn validates_arm64_disk_counts_memory_units_vcpus_boot_order_and_unc_paths() {
        let arm_bios = r#"<domain type='qemu'>
          <name>ArmBios</name>
          <memory unit='MiB'>1024</memory>
          <os><type arch='aarch64'>hvm</type></os>
          <devices><disk type='file' device='disk'><driver type='raw'/><source file='/tmp/a.img'/></disk></devices>
        </domain>"#;
        assert!(matches!(read_domain(Cursor::new(arm_bios)), Err(Error::Arm64RequiresUefi)));
        let arm_uefi = arm_bios.replace("<os>", "<os firmware='efi'>");
        let parsed_arm = read_domain(Cursor::new(arm_uefi)).unwrap();
        assert_eq!(parsed_arm.architecture, Some(Architecture::Aarch64));
        assert_eq!(parsed_arm.firmware, Firmware::Uefi);
        assert_eq!(parsed_arm.cpus, 1);
        assert_eq!(parsed_arm.disks[0].format, DiskFormat::Raw);

        let dup_xml = r#"<domain type='kvm'>
          <name>Dup</name>
          <memory unit='MB'>2048</memory>
          <os><type arch='x86_64'>hvm</type></os>
          <devices>
            <disk type='file' device='disk'><driver type='vmdk'/><source file='/tmp/a.vmdk'/></disk>
            <disk type='file' device='disk'><driver type='vmdk'/><source file='/tmp/a.vmdk'/></disk>
          </devices>
        </domain>"#;
        assert!(matches!(read_domain(Cursor::new(dup_xml)), Err(Error::DuplicateDiskPath)));

        let no_disk_xml = r#"<domain type='kvm'>
          <name>Empty</name>
          <memory unit='GB'>1</memory>
          <os><type arch='x86_64'>hvm</type></os>
          <devices><disk type='file' device='floppy'><source file='/tmp/f.img'/></disk></devices>
        </domain>"#;
        assert!(matches!(read_domain(Cursor::new(no_disk_xml)), Err(Error::NoDisks)));

        let five_disks_xml = r#"<domain type='kvm'>
          <name>TooMany</name>
          <memory unit='TiB'>1</memory>
          <os><type arch='x86_64'>hvm</type></os>
          <devices>
            <disk type='file' device='disk'><driver type='raw'/><source file='/tmp/1.raw'/></disk>
            <disk type='file' device='disk'><driver type='raw'/><source file='/tmp/2.raw'/></disk>
            <disk type='file' device='disk'><driver type='raw'/><source file='/tmp/3.raw'/></disk>
            <disk type='file' device='disk'><driver type='raw'/><source file='/tmp/4.raw'/></disk>
            <disk type='file' device='disk'><driver type='raw'/><source file='/tmp/5.raw'/></disk>
          </devices>
        </domain>"#;
        assert!(matches!(read_domain(Cursor::new(five_disks_xml)), Err(Error::TooManyDisks { max: 4 })));

        for (unit, raw, expected_mib) in [
            ("bytes", "10485760", 10),
            ("kib", "2097152", 2048),
            ("KB", "1048576", 1000),
            ("mib", "512", 512),
            ("MB", "1024", 977),
            ("gib", "2", 2048),
            ("GB", "2", 1908),
            ("TB", "1", 953_675),
        ] {
            let xml = format!(
                "<domain type='kvm'><name>Mem</name><memory unit='{unit}'>{raw}</memory><os><type>hvm</type></os><devices><disk type='file' device='disk'><driver type='vpc'/><source file='/tmp/d.vhd'/></disk></devices></domain>"
            );
            let parsed = read_domain(Cursor::new(xml)).unwrap();
            assert_eq!(parsed.memory_mib, expected_mib, "unit={unit}");
            assert_eq!(parsed.disks[0].format, DiskFormat::Vhd);
        }

        let current_vcpu = GNOME_BOXES_XML.replace("<vcpu placement='static'>4</vcpu>", "<vcpu current='2'>8</vcpu>");
        assert_eq!(read_domain(Cursor::new(&current_vcpu)).unwrap().cpus, 2);
        assert!(read_domain(Cursor::new(GNOME_BOXES_XML.replace("<vcpu placement='static'>4</vcpu>", "<vcpu current='9'>8</vcpu>"))).is_err());
        assert!(read_domain(Cursor::new(GNOME_BOXES_XML.replace("<vcpu placement='static'>4</vcpu>", "<vcpu current='0'>8</vcpu>"))).is_err());

        let ordered_xml = r#"<domain type='kvm'>
          <name>Ordered</name>
          <memory unit='MiB'>1024</memory>
          <os><type arch='x86_64'>hvm</type></os>
          <devices>
            <disk type='file' device='disk'><driver type='raw'/><source file='/tmp/data.raw'/></disk>
            <disk type='file' device='disk'><driver type='qcow2'/><source file='/tmp/boot.qcow2'/><boot order='1'/></disk>
            <disk type='file' device='disk'><driver type='raw'/><source file='/tmp/second.raw'/><boot order='2'/></disk>
          </devices>
        </domain>"#;
        let ordered = read_domain(Cursor::new(ordered_xml)).unwrap();
        assert_eq!(
            ordered.disks.iter().map(|d| d.path.to_string_lossy().into_owned()).collect::<Vec<_>>(),
            vec!["/tmp/boot.qcow2", "/tmp/second.raw", "/tmp/data.raw"]
        );
        assert!(matches!(read_domain(Cursor::new(ordered_xml.replace("order='2'", "order='1'"))), Err(Error::DuplicateBootOrder)));
        assert!(matches!(read_domain(Cursor::new(ordered_xml.replace("order='2'", "order='0'"))), Err(Error::InvalidBootOrder)));

        for share in [r"\\server\share\disk.qcow2", "//server/share/disk.qcow2", r"\\.\PhysicalDrive0"] {
            let unc_xml = GNOME_BOXES_XML.replace("/home/user/.local/share/gnome-boxes/images/fedora42", share);
            assert!(matches!(read_domain(Cursor::new(unc_xml)), Err(Error::NetworkOrDevicePath)), "share={share}");
        }
    }

    #[test]
    fn rejects_source_encryption_external_datastore_and_fdgroup() {
        let source_enc = r#"<domain type='kvm'>
          <name>EncSource</name>
          <memory unit='MiB'>512</memory>
          <os><type arch='x86_64'>hvm</type></os>
          <devices><disk type='file' device='disk'><driver type='qcow2'/><source file='/tmp/a.qcow2'><encryption format='luks'/></source></disk></devices>
        </domain>"#;
        assert!(matches!(read_domain(Cursor::new(source_enc)), Err(Error::EncryptedDisk)));

        let ext_data = r#"<domain type='kvm'>
          <name>ExtData</name>
          <memory unit='MiB'>512</memory>
          <os><type arch='x86_64'>hvm</type></os>
          <devices><disk type='file' device='disk'><driver type='qcow2'/><source file='/tmp/a.qcow2'><dataStore><source file='/tmp/a.raw'/></dataStore></source></disk></devices>
        </domain>"#;
        assert!(matches!(read_domain(Cursor::new(ext_data)), Err(Error::ExternalDataStoreUnsupported)));

        let fdgroup = r#"<domain type='kvm'>
          <name>FdGroup</name>
          <memory unit='MiB'>512</memory>
          <os><type arch='x86_64'>hvm</type></os>
          <devices><disk type='file' device='disk'><driver type='raw'/><source file='/tmp/display.raw' fdgroup='disk1'/></disk></devices>
        </domain>"#;
        assert!(matches!(read_domain(Cursor::new(fdgroup)), Err(Error::NonFileDisk)));
    }
}
