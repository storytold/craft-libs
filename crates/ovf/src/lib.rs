//! Bounded OVF 1.x/2.x descriptor reader, generator, and OVA container inspector (DMTF DSP0243).
//!
//! Copyright (c) 2026 BoxCraft contributors.
//! Extracted from BoxCraft, licensed under MIT OR Apache-2.0.
//!
//! Reads XML descriptors and validates OVA TAR member layout without opening external paths,
//! resolving URLs, or executing guest media.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use craft_xml::{Canonical, Doctype, El, Limits, Options};
use std::collections::HashSet;
use std::io::{self, Read, Seek, SeekFrom};

/// Maximum OVF XML descriptor size inspected or parsed (4 MiB).
pub const MAX_DESCRIPTOR_BYTES: usize = 4 * 1024 * 1024;

/// Default maximum disk size accepted by [`OvaOptions::default`] (128 GiB).
pub const DEFAULT_MAX_DISK_BYTES: u64 = 128 * 1024 * 1024 * 1024;

/// Conventional OVF descriptor member name inside an exported OVA.
pub const DEFAULT_DESCRIPTOR_NAME: &str = "appliance.ovf";

/// Conventional disk member name inside an exported OVA.
pub const DEFAULT_DISK_NAME: &str = "disk.vmdk";

const MAX_AUX_META: u64 = 256 * 1024;
const MAX_AUX_NVRAM: u64 = 16 * 1024 * 1024;
const MAX_AUX_ISO: u64 = 8 * 1024 * 1024 * 1024;
const TAR_BLOCK: usize = 512;

const OVF_NS_1: &str = "http://schemas.dmtf.org/ovf/envelope/1";
const OVF_NS_2: &str = "http://schemas.dmtf.org/ovf/envelope/2";
const VMW_NS: &str = "http://www.vmware.com/schema/ovf";
const RASD_NS: &str = "http://schemas.dmtf.org/wbem/wscim/1/cim-schema/2/CIM_ResourceAllocationSettingData";
const TPM_LEFT_OUT: &str = "state-not-exported";

const IDE_CONTROLLER: &str = "        <rasd:ElementName>IDE Controller</rasd:ElementName>
        <rasd:InstanceID>3</rasd:InstanceID>
        <rasd:ResourceSubType>PIIX4</rasd:ResourceSubType>
        <rasd:ResourceType>5</rasd:ResourceType>";

const SATA_CONTROLLER: &str = "        <rasd:ElementName>SATA Controller</rasd:ElementName>
        <rasd:InstanceID>3</rasd:InstanceID>
        <rasd:ResourceSubType>AHCI</rasd:ResourceSubType>
        <rasd:ResourceType>20</rasd:ResourceType>";

/// Guest CPU architecture recorded in an OVF optional machine section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Architecture {
    X86,
    X86_64,
    Aarch64,
}

impl Architecture {
    fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "x86" | "i386" | "i686" => Some(Self::X86),
            "x86_64" | "amd64" => Some(Self::X86_64),
            "aarch64" | "arm64" => Some(Self::Aarch64),
            _ => None,
        }
    }

    const fn as_tag(self) -> &'static str {
        match self {
            Self::X86 => "x86",
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::X86 => "x86",
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "Arm64",
        }
    }
}

/// Guest firmware mode recorded in an OVF descriptor or VMware extension config.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Firmware {
    Bios,
    Uefi,
}

impl Firmware {
    fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "bios" => Some(Self::Bios),
            "uefi" | "efi" => Some(Self::Uefi),
            _ => None,
        }
    }

    const fn as_tag(self) -> &'static str {
        match self {
            Self::Bios => "bios",
            Self::Uefi => "uefi",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Bios => "BIOS",
            Self::Uefi => "UEFI",
        }
    }
}

/// Supported disk image format referenced by a single-disk OVF descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DiskFormat {
    Raw,
    StreamVmdk,
}

/// Machine settings declared inside a single-system OVF descriptor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Declared {
    pub architecture: Option<Architecture>,
    pub firmware: Option<Firmware>,
    pub guest: Option<String>,
    pub cpus: Option<u16>,
    pub memory_mib: Option<u32>,
    pub tpm_left_out: bool,
}

/// High-level summary produced by inspecting an OVF descriptor or OVA prefix.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Appliance {
    pub systems: Vec<String>,
    pub disks: usize,
    pub networks: usize,
    pub disk_bytes: Option<u64>,
    pub machine: Option<Declared>,
}

/// Parsed single-system, single-disk OVF descriptor ready for OVA or local-disk import.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SingleDiskDescriptor {
    pub format: DiskFormat,
    pub name: String,
    pub file: String,
    pub size: Option<u64>,
    pub capacity: Option<u64>,
    pub declared: Declared,
}

/// Options controlling OVF XML inspection and optional custom machine-section parsing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct InspectOptions {
    /// Optional XML namespace URI for an optional `<MachineSection>` extension carrying
    /// `<Architecture>`, `<Firmware>`, `<Guest>`, and `<Tpm>`.
    pub extension_namespace: Option<String>,
}

impl InspectOptions {
    /// Construct options that also recognize an optional vendor `MachineSection` namespace.
    pub fn with_extension_namespace(namespace: impl Into<String>) -> Self {
        Self { extension_namespace: Some(namespace.into()) }
    }
}

/// Options controlling [`scan_ova`] validation.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct OvaOptions {
    pub max_disk_bytes: u64,
    pub inspect: InspectOptions,
}

impl Default for OvaOptions {
    fn default() -> Self {
        Self { max_disk_bytes: DEFAULT_MAX_DISK_BYTES, inspect: InspectOptions::default() }
    }
}

impl OvaOptions {
    /// Construct OVA options with an explicit disk cap and inspect options.
    pub fn new(max_disk_bytes: u64, inspect: InspectOptions) -> Self {
        Self { max_disk_bytes, inspect }
    }
}

/// Optional app-specific XML section appended to an exported OVF descriptor with `ovf:required="false"`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ExportExtension {
    pub prefix: String,
    pub namespace: String,
    pub info: String,
    pub tpm_left_out: bool,
}

impl ExportExtension {
    /// Construct an optional export extension block.
    pub fn new(prefix: impl Into<String>, namespace: impl Into<String>, info: impl Into<String>, tpm_left_out: bool) -> Self {
        Self { prefix: prefix.into(), namespace: namespace.into(), info: info.into(), tpm_left_out }
    }
}

/// Parameters for generating a single-disk OVF 1.x descriptor via [`write_descriptor`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ExportSpec {
    pub system_id: String,
    pub name: String,
    pub guest: String,
    pub architecture: Architecture,
    pub firmware: Firmware,
    pub cpus: u16,
    pub memory_mib: u32,
    pub capacity_bytes: u64,
    pub disk_file_bytes: u64,
    pub disk_name: String,
    pub extension: Option<ExportExtension>,
}

impl ExportSpec {
    /// Construct an export descriptor specification with standard defaults (`"disk.vmdk"`, 1 CPU, 1024 MiB RAM).
    pub fn new(
        system_id: impl Into<String>,
        name: impl Into<String>,
        guest: impl Into<String>,
        architecture: Architecture,
        firmware: Firmware,
    ) -> Self {
        Self {
            system_id: system_id.into(),
            name: name.into(),
            guest: guest.into(),
            architecture,
            firmware,
            cpus: 1,
            memory_mib: 1024,
            capacity_bytes: 0,
            disk_file_bytes: 0,
            disk_name: DEFAULT_DISK_NAME.to_owned(),
            extension: None,
        }
    }

    /// Set the virtual CPU count and RAM size in MiB.
    pub const fn with_resources(mut self, cpus: u16, memory_mib: u32) -> Self {
        self.cpus = cpus;
        self.memory_mib = memory_mib;
        self
    }

    /// Set the virtual disk capacity and compressed file size in bytes.
    pub const fn with_disk_sizes(mut self, capacity_bytes: u64, disk_file_bytes: u64) -> Self {
        self.capacity_bytes = capacity_bytes;
        self.disk_file_bytes = disk_file_bytes;
        self
    }

    /// Attach an optional vendor `MachineSection` extension block.
    pub fn with_extension(mut self, extension: ExportExtension) -> Self {
        self.extension = Some(extension);
        self
    }
}

/// Failure while inspecting, parsing, validating, or generating OVF/OVA data.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("expected a regular .ovf file first in the OVA within the 4 MiB preview limit")]
    InvalidOvaPreview,
    #[error("expected an OVF envelope")]
    ExpectedEnvelope,
    #[error("no virtual systems in the OVF envelope")]
    NoVirtualSystems,
    #[error("expected one OVF virtual system with one raw or stream-optimized VMDK disk")]
    InvalidSingleDiskDescriptor,
    #[error("expected a complete descriptor-first OVA with simple regular members")]
    InvalidArchive,
    #[error("the OVA's disk member is missing")]
    MissingDisk,
    #[error("appliance member names must be local filenames without paths or URLs")]
    UnsafeFilename,
    #[error("expected a sector-aligned disk within limit matching its declared file size")]
    InvalidDiskSize,
    #[error("text contains a character XML cannot represent")]
    InvalidXmlCharacter,
    #[error("OVF extension prefix or namespace is invalid or collides with built-in envelope namespaces")]
    InvalidExtension,
    #[error("invalid OVF XML: {0}")]
    Xml(String),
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

/// Validate that `name` is a safe local filename without paths, URLs, control characters,
/// or Windows reserved device names.
pub fn validate_local_filename(name: &str) -> Result<&str, Error> {
    if name.is_empty()
        || name.len() > 255
        || name.starts_with('.')
        || name.starts_with('-')
        || name.ends_with('.')
        || name.chars().next().is_some_and(char::is_whitespace)
        || name.chars().last().is_some_and(char::is_whitespace)
        || is_windows_reserved_name(name)
        || name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '%' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        Err(Error::UnsafeFilename)
    } else {
        Ok(name)
    }
}

fn parse_envelope(bytes: &[u8], options: &InspectOptions) -> Result<El, Error> {
    let mut pairs: Vec<(&str, &str)> = vec![("ovf", OVF_NS_1), ("ovf", OVF_NS_2), ("rasd", RASD_NS), ("vmw", VMW_NS)];
    if let Some(ns) = options.extension_namespace.as_deref() {
        pairs.push(("ext", ns));
    }
    let canonical = Canonical::new(&pairs);
    let mut xml_options = Options::canonical(&canonical).strict().with_limits(Limits {
        max_input: MAX_DESCRIPTOR_BYTES,
        max_depth: 64,
        max_nodes: 100_000,
        max_elements: 50_000,
        max_attrs: 128,
        max_attrs_total: 100_000,
    });
    xml_options.doctype = Doctype::Reject;
    let root = xml_options.parse(bytes).map_err(|err| Error::Xml(err.to_string()))?;
    if !root.is("ovf:Envelope") {
        return Err(Error::ExpectedEnvelope);
    }
    Ok(root)
}

fn declared(system: &El) -> Declared {
    let section = system.child("ext:MachineSection");
    let own = |name: &'static str| section.and_then(|s| s.child_text(name)).map(|text| text.trim().to_owned());
    let hardware = system.child("ovf:VirtualHardwareSection");
    let quantity = |kind: &str| {
        let mut items = hardware
            .into_iter()
            .flat_map(|h| h.children("ovf:Item"))
            .filter(|item| item.child_text("rasd:ResourceType").is_some_and(|t| t.trim() == kind));
        let item = items.next().filter(|_| items.next().is_none())?;
        let count = item.child_text("rasd:VirtualQuantity")?.trim().parse::<u64>().ok()?;
        Some((count, item.child_text("rasd:AllocationUnits").map(|u| u.trim().to_owned())))
    };
    let architecture = own("ext:Architecture").as_deref().and_then(Architecture::parse);
    let vmware = || {
        let mut keys = hardware.into_iter().flat_map(|h| h.children("vmw:Config"));
        let value = keys.find(|c| c.attr("vmw:key") == Some("firmware"))?.attr("vmw:value")?;
        Some(value.to_owned())
    };
    let firmware = own("ext:Firmware").or_else(vmware).as_deref().and_then(Firmware::parse);
    let guest = own("ext:Guest").filter(|guest| !guest.is_empty() && guest.chars().count() <= 80 && !guest.chars().any(char::is_control));
    let cpus = quantity("3").and_then(|(count, _)| u16::try_from(count).ok()).filter(|n| (1..=1024).contains(n));
    let memory_mib = quantity("4")
        .and_then(|(count, units)| {
            let bytes: u64 = match units.as_deref()? {
                "byte" | "bytes" => 1,
                "byte * 2^10" | "KiloBytes" => 1 << 10,
                "byte * 2^20" | "MegaBytes" => 1 << 20,
                "byte * 2^30" | "GigaBytes" => 1 << 30,
                _ => return None,
            };
            u32::try_from(count.checked_mul(bytes)? >> 20).ok()
        })
        .filter(|mib| (4..=16_777_216).contains(mib));
    let tpm_left_out = own("ext:Tpm").as_deref() == Some(TPM_LEFT_OUT);
    Declared { architecture, firmware, guest, cpus, memory_mib, tpm_left_out }
}

fn disk_capacity(disk: &El) -> Result<Option<u64>, ()> {
    let multiplier = match disk.attr("ovf:capacityAllocationUnits").unwrap_or("byte") {
        "byte" => 1,
        units => {
            let power = units.strip_prefix("byte * 2^").ok_or(())?.parse::<u32>().map_err(drop)?;
            1_u64.checked_shl(power).ok_or(())?
        }
    };
    disk.attr("ovf:capacity").map(|n| n.parse::<u64>().ok().and_then(|n| n.checked_mul(multiplier)).ok_or(())).transpose()
}

/// Inspect raw OVF descriptor XML bytes and summarize systems, disks, networks, and declared settings.
pub fn inspect_descriptor(bytes: &[u8], options: &InspectOptions) -> Result<Appliance, Error> {
    let root = parse_envelope(bytes, options)?;
    let systems: Vec<_> = root
        .find_all("ovf:VirtualSystem")
        .map(|system| {
            system
                .child_text("ovf:Name")
                .map(|text| text.trim().to_owned())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| system.attr("ovf:id").unwrap_or("Unnamed").to_owned())
        })
        .collect();
    if systems.is_empty() {
        return Err(Error::NoVirtualSystems);
    }
    let disks = root.children("ovf:DiskSection").map(|section| section.children("ovf:Disk").count()).sum();
    let networks = root.children("ovf:NetworkSection").map(|section| section.children("ovf:Network").count()).sum();
    let machine = root.find_all("ovf:VirtualSystem").next().filter(|_| systems.len() == 1).map(declared);
    let mut listed = root.children("ovf:DiskSection").flat_map(|section| section.children("ovf:Disk"));
    let disk_bytes = listed.next().filter(|_| listed.next().is_none()).and_then(|disk| disk_capacity(disk).ok().flatten()).filter(|bytes| *bytes > 0);
    Ok(Appliance { systems, disks, networks, disk_bytes, machine })
}

/// Inspect the leading prefix of a descriptor-first OVA TAR container (at least header + OVF bytes).
pub fn inspect_ova_prefix(bytes: &[u8], options: &InspectOptions) -> Result<Appliance, Error> {
    let Some(listing) = craft_tar::tar(bytes, 1) else {
        return Err(Error::InvalidOvaPreview);
    };
    let Some(member) = listing.members.first() else {
        return Err(Error::InvalidOvaPreview);
    };
    if member.kind != craft_tar::MemberKind::File || !member.name.to_ascii_lowercase().ends_with(".ovf") || member.size > MAX_DESCRIPTOR_BYTES as u64
    {
        return Err(Error::InvalidOvaPreview);
    }
    let Ok(start) = usize::try_from(member.data_offset) else {
        return Err(Error::InvalidOvaPreview);
    };
    let xml = bytes.get(start..).and_then(|body| body.get(..member.size as usize)).ok_or(Error::InvalidOvaPreview)?;
    inspect_descriptor(xml, options)
}

/// Parse a single-system, single-disk OVF descriptor referencing one raw or `streamOptimized` VMDK disk.
pub fn read_single_disk_descriptor(input: impl Read, options: &InspectOptions) -> Result<SingleDiskDescriptor, Error> {
    let mut data = Vec::new();
    input.take(MAX_DESCRIPTOR_BYTES as u64 + 1).read_to_end(&mut data)?;
    let root = parse_envelope(&data, options)?;
    let system = root.child("ovf:VirtualSystem").ok_or(Error::InvalidSingleDiskDescriptor)?;
    if root.find_all("ovf:VirtualSystem").count() != 1 {
        return Err(Error::InvalidSingleDiskDescriptor);
    }
    let name = system
        .child_text("ovf:Name")
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| system.attr("ovf:id").unwrap_or("Imported appliance").to_owned());
    let mut disks = root.children("ovf:DiskSection").flat_map(|s| s.children("ovf:Disk"));
    let disk = disks.next().ok_or(Error::InvalidSingleDiskDescriptor)?;
    if disks.next().is_some() || disk.attr("ovf:parentRef").is_some() {
        return Err(Error::InvalidSingleDiskDescriptor);
    }
    let format = match disk.attr("ovf:format") {
        Some(value) if value.eq_ignore_ascii_case("raw") => DiskFormat::Raw,
        Some(
            "http://www.vmware.com/interfaces/specifications/vmdk.html#streamOptimized"
            | "https://www.vmware.com/interfaces/specifications/vmdk.html#streamOptimized",
        ) => DiskFormat::StreamVmdk,
        _ => return Err(Error::InvalidSingleDiskDescriptor),
    };
    let id = disk.attr("ovf:fileRef").filter(|id| !id.is_empty()).ok_or(Error::InvalidSingleDiskDescriptor)?;
    let mut references = root.children("ovf:References").flat_map(|s| s.children("ovf:File")).filter(|file| file.attr("ovf:id") == Some(id));
    let file = references.next().ok_or(Error::InvalidSingleDiskDescriptor)?;
    if references.next().is_some() || file.attr("ovf:compression").is_some() || file.attr("ovf:chunkSize").is_some() {
        return Err(Error::InvalidSingleDiskDescriptor);
    }
    let href = validate_local_filename(file.attr("ovf:href").ok_or(Error::InvalidSingleDiskDescriptor)?)?;
    let size = file.attr("ovf:size").map(str::parse::<u64>).transpose().map_err(|_| Error::InvalidSingleDiskDescriptor)?;
    let capacity = disk_capacity(disk).map_err(|()| Error::InvalidSingleDiskDescriptor)?;
    Ok(SingleDiskDescriptor { format, name, file: href.to_owned(), size, capacity, declared: declared(system) })
}

/// Verify that an actual disk byte length is sector-aligned, within `max_disk_bytes`, and
/// consistent with the descriptor's declared file size and raw capacity.
pub fn check_disk_size(desc: &SingleDiskDescriptor, size: u64, max_disk_bytes: u64) -> Result<(), Error> {
    if size == 0
        || size > max_disk_bytes
        || !size.is_multiple_of(512)
        || desc.size.is_some_and(|expected| expected != size)
        || (desc.format == DiskFormat::Raw && desc.capacity.is_some_and(|capacity| capacity != size))
    {
        return Err(Error::InvalidDiskSize);
    }
    Ok(())
}

fn allowed_aux_member(name: &str, size: u64) -> bool {
    let lower = name.to_ascii_lowercase();
    (size <= MAX_AUX_META && (lower.ends_with(".mf") || lower.ends_with(".cert")))
        || (size <= MAX_AUX_NVRAM && lower.ends_with(".nvram"))
        || (size <= MAX_AUX_ISO && lower.ends_with(".iso"))
}

/// Validate a complete descriptor-first OVA TAR container and return
/// `(descriptor, disk_offset, disk_length)` without copying media bytes.
pub fn scan_ova(input: &mut (impl Read + Seek), options: &OvaOptions) -> Result<(SingleDiskDescriptor, u64, u64), Error> {
    let end = input.seek(SeekFrom::End(0))?;
    if end > options.max_disk_bytes.saturating_add(MAX_AUX_ISO).saturating_add(32 * 1024 * 1024) {
        return Err(Error::InvalidArchive);
    }
    input.seek(SeekFrom::Start(0))?;
    let mut names = HashSet::new();
    let mut descriptor: Option<SingleDiskDescriptor> = None;
    let mut found = None;
    let mut header = [0u8; TAR_BLOCK];
    for _ in 0..16 {
        let at_end = input.stream_position()? == end;
        if !at_end {
            input.read_exact(&mut header)?;
        }
        if at_end || header == [0u8; TAR_BLOCK] {
            let pos = input.stream_position()?;
            let padding = end.checked_sub(pos).filter(|n| at_end || (512..=1024 * 1024).contains(n)).ok_or(Error::InvalidArchive)?;
            let mut tail = vec![0u8; padding as usize];
            input.read_exact(&mut tail)?;
            if tail.iter().any(|&byte| byte != 0) {
                return Err(Error::InvalidArchive);
            }
            let descriptor = descriptor.ok_or(Error::InvalidArchive)?;
            let (offset, length) = found.ok_or(Error::MissingDisk)?;
            return Ok((descriptor, offset, length));
        }
        if !matches!(header[156], 0 | b'0') {
            return Err(Error::InvalidArchive);
        }
        let listing = craft_tar::tar(&header, 1).ok_or(Error::InvalidArchive)?;
        let member = listing.members.first().ok_or(Error::InvalidArchive)?;
        let name = validate_local_filename(&member.name)?;
        if member.kind != craft_tar::MemberKind::File || !names.insert(name.to_ascii_lowercase()) {
            return Err(Error::InvalidArchive);
        }
        let start = input.stream_position()?;
        let padded = member.size.checked_add(511).ok_or(Error::InvalidArchive)? & !511;
        let next = start.checked_add(padded).filter(|&next| next <= end).ok_or(Error::InvalidArchive)?;
        if let Some(ref desc) = descriptor {
            if name == desc.file {
                check_disk_size(desc, member.size, options.max_disk_bytes)?;
                found = Some((start, member.size));
            } else if !allowed_aux_member(name, member.size) {
                return Err(Error::InvalidArchive);
            }
        } else {
            if !name.to_ascii_lowercase().ends_with(".ovf") || member.size > MAX_DESCRIPTOR_BYTES as u64 {
                return Err(Error::InvalidArchive);
            }
            descriptor = Some(read_single_disk_descriptor((&mut *input).take(member.size), &options.inspect)?);
        }
        input.seek(SeekFrom::Start(next))?;
    }
    Err(Error::InvalidArchive)
}

fn is_valid_extension_prefix(prefix: &str) -> bool {
    const RESERVED_PREFIXES: &[&str] = &["ovf", "vssd", "rasd", "vbox", "vmw"];
    !prefix.is_empty()
        && !prefix.contains(':')
        && craft_xml::is_name(prefix)
        && !prefix.to_ascii_lowercase().starts_with("xml")
        && !RESERVED_PREFIXES.contains(&prefix)
}

/// Generate a single-disk OVF 1.x XML descriptor referencing a `streamOptimized` VMDK disk.
pub fn write_descriptor(spec: &ExportSpec) -> Result<String, Error> {
    if !spec.system_id.chars().chain(spec.name.chars()).chain(spec.guest.chars()).all(craft_xml::is_xml_char) {
        return Err(Error::InvalidXmlCharacter);
    }
    validate_local_filename(&spec.disk_name)?;
    let (hint, controller) = match spec.architecture {
        Architecture::X86 => (Some("Other"), IDE_CONTROLLER),
        Architecture::X86_64 => (Some("Other_64"), IDE_CONTROLLER),
        Architecture::Aarch64 => (None, SATA_CONTROLLER),
    };
    let uefi = spec.firmware == Firmware::Uefi;
    let name = craft_xml::esc(&spec.name);
    let guest = craft_xml::esc(&spec.guest);
    let system_id_text = craft_xml::esc(&spec.system_id);
    let system_id_attr = craft_xml::esc_attr(&spec.system_id);
    let disk_name_attr = craft_xml::esc_attr(&spec.disk_name);
    let cpus = spec.cpus;
    let memory = spec.memory_mib;
    let capacity = spec.capacity_bytes;
    let length = spec.disk_file_bytes;
    let label = spec.architecture.label();
    let boot = spec.firmware.label();
    let hint_xml = hint.map_or(String::new(), |kind| format!("\n      <vbox:OSType ovf:required=\"false\">{kind}</vbox:OSType>"));
    let efi_xml = if uefi { "\n      <vmw:Config ovf:required=\"false\" vmw:key=\"firmware\" vmw:value=\"efi\"/>" } else { "" };

    let (ext_ns_attr, ext_section) = match &spec.extension {
        Some(ext) => {
            if !is_valid_extension_prefix(&ext.prefix) || ext.namespace.is_empty() {
                return Err(Error::InvalidExtension);
            }
            if !ext.namespace.chars().chain(ext.info.chars()).all(craft_xml::is_xml_char) {
                return Err(Error::InvalidXmlCharacter);
            }
            let p = &ext.prefix;
            let arch = spec.architecture.as_tag();
            let fw = spec.firmware.as_tag();
            let info = craft_xml::esc(&ext.info);
            let vars = if uefi { format!("\n      <{p}:UefiVariables>not-exported</{p}:UefiVariables>") } else { String::new() };
            let tpm = if ext.tpm_left_out { format!("\n      <{p}:Tpm>{TPM_LEFT_OUT}</{p}:Tpm>") } else { String::new() };
            (
                format!("\n          xmlns:{p}=\"{}\"", craft_xml::esc_attr(&ext.namespace)),
                format!(
                    "\n    <{p}:MachineSection ovf:required=\"false\">\n      <Info>{info}</Info>\n      <{p}:Architecture>{arch}</{p}:Architecture>\n      <{p}:Firmware>{fw}</{p}:Firmware>\n      <{p}:Guest>{guest}</{p}:Guest>{vars}{tpm}\n    </{p}:MachineSection>"
                ),
            )
        }
        None => (String::new(), String::new()),
    };

    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Envelope xmlns="http://schemas.dmtf.org/ovf/envelope/1"
          xmlns:ovf="http://schemas.dmtf.org/ovf/envelope/1"
          xmlns:vssd="http://schemas.dmtf.org/wbem/wscim/1/cim-schema/2/CIM_VirtualSystemSettingData"
          xmlns:rasd="{RASD_NS}"
          xmlns:vbox="http://www.virtualbox.org/ovf/machine"
          xmlns:vmw="{VMW_NS}"{ext_ns_attr}>
  <References><File ovf:id="file1" ovf:href="{disk_name_attr}" ovf:size="{length}"/></References>
  <DiskSection>
    <Info>Virtual disks</Info>
    <Disk ovf:diskId="disk1" ovf:fileRef="file1" ovf:capacity="{capacity}" ovf:capacityAllocationUnits="byte"
          ovf:format="http://www.vmware.com/interfaces/specifications/vmdk.html#streamOptimized"/>
  </DiskSection>
  <VirtualSystem ovf:id="{system_id_attr}">
    <Info>Powered-off {label} machine for {boot} boot</Info>
    <Name>{name}</Name>
    <OperatingSystemSection ovf:id="1">
      <Info>Guest operating system</Info>
      <Description>{guest}</Description>{hint_xml}
    </OperatingSystemSection>
    <VirtualHardwareSection>
      <Info>Virtual hardware</Info>
      <System>
        <vssd:ElementName>Virtual Hardware Family</vssd:ElementName>
        <vssd:InstanceID>0</vssd:InstanceID>
        <vssd:VirtualSystemIdentifier>{system_id_text}</vssd:VirtualSystemIdentifier>
        <vssd:VirtualSystemType>virtualbox-2.2</vssd:VirtualSystemType>
      </System>
      <Item>
        <rasd:AllocationUnits>count</rasd:AllocationUnits>
        <rasd:ElementName>Virtual CPUs</rasd:ElementName>
        <rasd:InstanceID>1</rasd:InstanceID>
        <rasd:ResourceType>3</rasd:ResourceType>
        <rasd:VirtualQuantity>{cpus}</rasd:VirtualQuantity>
      </Item>
      <Item>
        <rasd:AllocationUnits>byte * 2^20</rasd:AllocationUnits>
        <rasd:ElementName>Memory</rasd:ElementName>
        <rasd:InstanceID>2</rasd:InstanceID>
        <rasd:ResourceType>4</rasd:ResourceType>
        <rasd:VirtualQuantity>{memory}</rasd:VirtualQuantity>
      </Item>
      <Item>
        <rasd:Address>0</rasd:Address>
{controller}
      </Item>
      <Item>
        <rasd:AddressOnParent>0</rasd:AddressOnParent>
        <rasd:ElementName>Virtual Disk</rasd:ElementName>
        <rasd:HostResource>ovf:/disk/disk1</rasd:HostResource>
        <rasd:InstanceID>4</rasd:InstanceID>
        <rasd:Parent>3</rasd:Parent>
        <rasd:ResourceType>17</rasd:ResourceType>
      </Item>{efi_xml}
    </VirtualHardwareSection>{ext_section}
  </VirtualSystem>
</Envelope>
"#
    ))
}

#[cfg(test)]
mod tests {
    use super::{
        Architecture, DEFAULT_MAX_DISK_BYTES, DiskFormat, Error, ExportExtension, ExportSpec, Firmware, InspectOptions, OvaOptions, check_disk_size,
        inspect_descriptor, inspect_ova_prefix, read_single_disk_descriptor, scan_ova, validate_local_filename, write_descriptor,
    };
    use std::io::Cursor;

    fn descriptor_xml(href: &str) -> String {
        format!(
            r#"<Envelope xmlns="http://schemas.dmtf.org/ovf/envelope/1" xmlns:o="http://schemas.dmtf.org/ovf/envelope/1">
            <References><File o:id="d" o:href="{href}" o:size="1024"/></References>
            <DiskSection><Disk o:diskId="disk" o:fileRef="d" o:format="raw" o:capacity="1" o:capacityAllocationUnits="byte * 2^10"/></DiskSection>
            <VirtualSystem o:id="unit"><Name>Test VM</Name></VirtualSystem></Envelope>"#,
        )
    }

    fn tar_member(name: &str, flag: u8, bytes: &[u8]) -> Vec<u8> {
        let mut header = [0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[124..136].copy_from_slice(format!("{:011o}\0", bytes.len()).as_bytes());
        header[148..156].fill(b' ');
        header[156] = flag;
        header[257..263].copy_from_slice(b"ustar\0");
        let sum = header.iter().map(|&b| u32::from(b)).sum::<u32>();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        let mut output = header.to_vec();
        output.extend_from_slice(bytes);
        output.resize(output.len().next_multiple_of(512), 0);
        output
    }

    #[test]
    fn descriptor_checks_references_and_geometry() {
        let input = descriptor_xml("machine.raw");
        let desc = read_single_disk_descriptor(input.as_bytes(), &InspectOptions::default()).unwrap();
        assert_eq!(desc.name, "Test VM");
        assert_eq!(desc.file, "machine.raw");
        assert_eq!(desc.format, DiskFormat::Raw);
        assert!(check_disk_size(&desc, 1024, DEFAULT_MAX_DISK_BYTES).is_ok());
        assert!(check_disk_size(&desc, 512, DEFAULT_MAX_DISK_BYTES).is_err());
        for href in ["../disk.raw", "/abs.raw", "https://example.org/a.raw", "%2e%2e.raw", "a\\b.raw"] {
            assert!(read_single_disk_descriptor(descriptor_xml(href).as_bytes(), &InspectOptions::default()).is_err());
        }
        assert!(read_single_disk_descriptor(input.replace("format=\"raw\"", "format=\"vmdk\"").as_bytes(), &InspectOptions::default()).is_err());
    }

    #[test]
    fn archive_validates_exact_range_and_rejects_links_duplicates_and_truncation() {
        let head = tar_member("machine.ovf", b'0', descriptor_xml("machine.raw").as_bytes());
        let disk = [73u8; 1024];
        let mut valid = head.clone();
        valid.extend(tar_member("machine.raw", b'0', &disk));
        valid.extend([0; 1024]);
        let opts = OvaOptions::default();
        let (_, offset, len) = scan_ova(&mut Cursor::new(&valid), &opts).unwrap();
        assert_eq!(&valid[offset as usize..(offset + len) as usize], &disk);

        let summary = inspect_ova_prefix(&valid, &InspectOptions::default()).unwrap();
        assert_eq!(summary.systems, vec!["Test VM"]);
        assert_eq!(summary.disks, 1);
        assert_eq!(summary.disk_bytes, Some(1024));

        for flag in *b"12xS" {
            let mut invalid = head.clone();
            invalid.extend(tar_member("machine.raw", flag, &disk));
            invalid.extend([0; 1024]);
            assert!(scan_ova(&mut Cursor::new(invalid), &opts).is_err());
        }
        let mut duplicate = valid[..valid.len() - 1024].to_vec();
        duplicate.extend(tar_member("MACHINE.RAW", b'0', &disk));
        duplicate.extend([0; 1024]);
        assert!(scan_ova(&mut Cursor::new(duplicate), &opts).is_err());

        let bare = &valid[..valid.len() - 1024];
        assert_eq!(scan_ova(&mut Cursor::new(bare), &opts).unwrap().2, 1024);
        assert!(scan_ova(&mut Cursor::new(&bare[..bare.len() - 512]), &opts).is_err());
        assert!(matches!(scan_ova(&mut Cursor::new(&head), &opts), Err(Error::MissingDisk)));

        for (aux_name, aux_data) in [("Lab.nvram", vec![0u8; 8684]), ("tools.iso", vec![0u8; 2048])] {
            let mut with_aux = head.clone();
            with_aux.extend(tar_member("machine.raw", b'0', &disk));
            with_aux.extend(tar_member(aux_name, b'0', &aux_data));
            with_aux.extend([0; 1024]);
            let (_, off, len) = scan_ova(&mut Cursor::new(&with_aux), &opts).unwrap();
            assert_eq!(&with_aux[off as usize..(off + len) as usize], &disk, "{aux_name}");
        }

        let mut extra_disk = head.clone();
        extra_disk.extend(tar_member("machine.raw", b'0', &disk));
        extra_disk.extend(tar_member("second.vmdk", b'0', &disk));
        extra_disk.extend([0; 1024]);
        assert!(scan_ova(&mut Cursor::new(extra_disk), &opts).is_err());
    }

    #[test]
    fn write_descriptor_round_trips_with_extension_and_xml_escaping() {
        let spec = ExportSpec::new("vm-1", "Lab < A & B >", "Linux & BSD", Architecture::Aarch64, Firmware::Uefi)
            .with_resources(4, 4096)
            .with_disk_sizes(8 * 1024 * 1024, 1024)
            .with_extension(ExportExtension::new("vendor", "https://example.invalid/ovf/1", "Vendor machine settings", true));
        let xml = write_descriptor(&spec).unwrap();
        let opts = InspectOptions::with_extension_namespace("https://example.invalid/ovf/1");
        let desc = read_single_disk_descriptor(xml.as_bytes(), &opts).unwrap();
        assert_eq!(desc.name, "Lab < A & B >");
        assert_eq!(desc.format, DiskFormat::StreamVmdk);
        assert_eq!(desc.capacity, Some(8 * 1024 * 1024));
        assert_eq!(desc.declared.architecture, Some(Architecture::Aarch64));
        assert_eq!(desc.declared.firmware, Some(Firmware::Uefi));
        assert_eq!(desc.declared.guest.as_deref(), Some("Linux & BSD"));
        assert_eq!(desc.declared.cpus, Some(4));
        assert_eq!(desc.declared.memory_mib, Some(4096));
        assert!(desc.declared.tpm_left_out);

        let inspected = inspect_descriptor(xml.as_bytes(), &opts).unwrap();
        assert_eq!(inspected.machine, Some(desc.declared));

        // Quotes in system_id are attribute-escaped so the descriptor parses cleanly.
        let quoted = ExportSpec::new("vm\"1", "Quoted", "Linux", Architecture::X86_64, Firmware::Bios);
        let quoted_xml = write_descriptor(&quoted).unwrap();
        assert!(read_single_disk_descriptor(quoted_xml.as_bytes(), &InspectOptions::default()).is_ok());

        // Built-in or invalid extension prefixes must be rejected.
        for bad_prefix in ["ovf", "vssd", "rasd", "vbox", "vmw", "xmlbad", "bad:prefix", ""] {
            let bad = ExportSpec::new("vm-1", "Bad", "Linux", Architecture::X86_64, Firmware::Bios).with_extension(ExportExtension::new(
                bad_prefix,
                "urn:vendor",
                "Settings",
                false,
            ));
            assert!(matches!(write_descriptor(&bad), Err(Error::InvalidExtension)), "prefix={bad_prefix:?}");
        }
    }

    #[test]
    fn local_filename_validation_rejects_paths_urls_and_reserved_names() {
        for good in ["machine.raw", "Debian(1).vmdk", "_lab.vmdk", "Büro.vdi", "{98c2bac9-1234-4567-89ab-cdef01234567}.vdi", "disk[0]+backup.vhd"] {
            assert_eq!(validate_local_filename(good).unwrap(), good, "{good}");
        }
        let too_long = "a".repeat(256);
        for bad in [
            "",
            ".",
            "..",
            ".hidden.vdi",
            "-flag.vmdk",
            "disk.vdi ",
            " disk.vdi",
            "disk.vdi.",
            "../disk.raw",
            "/abs.raw",
            "a/b.raw",
            "a\\b.raw",
            "https://example.org/a.raw",
            "C:disk.vmdk",
            "%2e%2e.raw",
            "bad\0.vdi",
            "CON.vmdk",
            "nul.vdi",
            "LPT1",
            "COM\u{00B9}.vmdk",
            "LPT\u{00B3}.vdi",
            too_long.as_str(),
        ] {
            assert!(validate_local_filename(bad).is_err(), "{bad:?}");
        }
    }
}
