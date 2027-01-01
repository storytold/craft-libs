//! Parser for cold VirtualBox `.vbox` machine definitions and cold disk snapshot trees.
//!
//! Copyright (c) 2026 BoxCraft contributors.
//! Extracted from BoxCraft, licensed under MIT OR Apache-2.0.
//!
//! Reads machine metadata, registered media, and snapshot topology without opening any disks
//! or resolving non-local paths.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use craft_xml::{Canonical, Doctype, El, Limits, Options};
use std::collections::{HashMap, HashSet};
use std::io::{self, Read};

/// Maximum `.vbox` XML input size read by [`read_machine`] (4 MiB).
pub const MAX_XML_BYTES: usize = 4 * 1024 * 1024;

/// Maximum attached disks supported per machine.
pub const MAX_DISKS: usize = 4;

/// Maximum snapshots accepted in a cold snapshot tree.
pub const SNAPSHOT_LIMIT: usize = 32;

// VirtualBox 7 writes the virtualbox.org namespace; older settings files used innotek.de.
const NS: Canonical<'static> = Canonical::new(&[("vbox", "http://www.virtualbox.org/"), ("vbox", "http://www.innotek.de/VirtualBox-settings")]);

/// Platform architecture explicitly declared by a `.vbox` file (`None` when x86 / unspecified).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Architecture {
    Aarch64,
}

/// Guest firmware mode declared by a `.vbox` file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Firmware {
    Bios,
    Uefi,
}

/// Supported virtual disk medium formats in a `.vbox` media registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MediumFormat {
    Vdi,
    Vhd,
    Vmdk,
}

/// One registered virtual disk medium in a cold snapshot tree.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Medium {
    pub id: [u8; 16],
    pub parent: Option<[u8; 16]>,
    pub file: String,
    pub format: MediumFormat,
}

/// One cold snapshot checkpoint in a `.vbox` snapshot tree.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Snapshot {
    pub id: [u8; 16],
    pub name: String,
    pub parent: Option<String>,
    /// Medium UUID attached to each disk slot at this checkpoint, in sorted slot order.
    pub media: Vec<[u8; 16]>,
    pub cpus: u16,
    pub memory_mib: u32,
}

/// Parsed cold snapshot tree attached to a `.vbox` machine.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ColdSnapshots {
    pub media: Vec<Medium>,
    pub snapshots: Vec<Snapshot>,
    /// Current medium UUID attached to each disk slot, in sorted slot order.
    pub current: Vec<[u8; 16]>,
    pub current_parent: String,
}

/// Settings, disk paths, and optional cold snapshot tree extracted from one `.vbox` file.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Machine {
    pub name: String,
    pub architecture: Option<Architecture>,
    pub guest: Option<String>,
    pub cpus: u16,
    pub memory_mib: u32,
    pub firmware: Firmware,
    pub files: Vec<String>,
    pub snapshots: Option<ColdSnapshots>,
}

/// Failure while parsing or validating a `.vbox` machine file.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("expected one standalone VirtualBox machine with locally registered disks")]
    Invalid,
    #[error("invalid VirtualBox settings XML: {0}")]
    Xml(String),
    #[error("VirtualBox machine has saved or encrypted VM state; shut it down before importing")]
    SavedOrEncryptedState,
    #[error("unsupported VirtualBox platform architecture")]
    UnsupportedArchitecture,
    #[error("unsupported VirtualBox firmware type")]
    UnsupportedFirmware,
    #[error("an Arm64 machine needs UEFI firmware")]
    Arm64RequiresUefi,
    #[error("linked, encrypted, or special VirtualBox media are not supported")]
    UnsupportedMedia,
    #[error("VirtualBox disk location must be a nearby filename without paths or URLs")]
    UnsafeDiskLocation,
    #[error("expected VirtualBox machine with nearby VDI, VHD, or sparse VMDK disks")]
    UnsupportedDiskFormat,
    #[error("VirtualBox machine exceeds maximum of {max} disks")]
    TooManyDisks { max: usize },
    #[error("multiple disk controllers require an explicit boot-disk mapping")]
    MultipleControllers,
    #[error("snapshot import requires a powered-off VM with matching local VDI, VHD, or sparse VMDK cold disk checkpoints")]
    UnsupportedSnapshot,
    #[error("VirtualBox snapshot names must be non-empty, control-free, and unique")]
    InvalidSnapshotName,
    #[error("VirtualBox snapshots change attached disk slots; only checkpoints with matching disk topology are supported")]
    SnapshotTopologyChanged,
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

fn parse_uuid(text: &str) -> Option<[u8; 16]> {
    let inner = text.strip_prefix('{').and_then(|s| s.strip_suffix('}')).unwrap_or(text);
    let hyphenated = inner.len() == 36;
    if !hyphenated && inner.len() != 32 {
        return None;
    }
    let mut hex = [0u8; 32];
    let mut idx = 0usize;
    for (pos, byte) in inner.bytes().enumerate() {
        if hyphenated && matches!(pos, 8 | 13 | 18 | 23) {
            if byte != b'-' {
                return None;
            }
            continue;
        }
        if !byte.is_ascii_hexdigit() || idx >= 32 {
            return None;
        }
        hex[idx] = byte;
        idx += 1;
    }
    if idx != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (slot, pair) in out.iter_mut().zip(hex.as_chunks::<2>().0) {
        let s = std::str::from_utf8(pair).ok()?;
        *slot = u8::from_str_radix(s, 16).ok()?;
    }
    Some(out)
}

fn optional<'a>(node: &'a El, name: &'static str) -> Result<Option<&'a El>, Error> {
    let mut all = node.children(name);
    let first = all.next();
    if all.next().is_some() {
        return Err(Error::Invalid);
    }
    Ok(first)
}

fn one<'a>(node: &'a El, name: &'static str) -> Result<&'a El, Error> {
    optional(node, name)?.ok_or(Error::Invalid)
}

fn attr_uuid(node: &El, attr: &str) -> Result<[u8; 16], Error> {
    node.attr(attr).and_then(parse_uuid).filter(|id| *id != [0; 16]).ok_or(Error::Invalid)
}

fn parse_standalone_disks(machine: &El, hardware: &El, registry: &El) -> Result<Vec<String>, Error> {
    let mut registered: HashMap<[u8; 16], &str> = HashMap::new();
    for disk in registry.children("vbox:HardDisk") {
        if disk.children("vbox:HardDisk").next().is_some()
            || disk.children("vbox:Property").next().is_some()
            || disk.attr("type").is_some_and(|kind| kind != "Normal")
            || disk.attr("autoReset").is_some_and(|value| value != "false")
        {
            return Err(Error::UnsupportedMedia);
        }
        let file = disk.attr("location").ok_or(Error::Invalid)?;
        if !is_safe_local_filename(file) {
            return Err(Error::UnsafeDiskLocation);
        }
        let ext = file.rsplit_once('.').map(|(_, ext)| ext).unwrap_or_default();
        if !["VDI", "VHD", "VMDK"]
            .iter()
            .any(|kind| ext.eq_ignore_ascii_case(kind) && disk.attr("format").is_some_and(|fmt| fmt.eq_ignore_ascii_case(kind)))
        {
            return Err(Error::UnsupportedDiskFormat);
        }
        if registered.values().any(|name| name.eq_ignore_ascii_case(file)) || registered.insert(attr_uuid(disk, "uuid")?, file).is_some() {
            return Err(Error::Invalid);
        }
        if registered.len() > MAX_DISKS {
            return Err(Error::TooManyDisks { max: MAX_DISKS });
        }
    }
    let storage = match (optional(machine, "vbox:StorageControllers")?, optional(hardware, "vbox:StorageControllers")?) {
        (Some(storage), None) | (None, Some(storage)) => storage,
        _ => return Err(Error::Invalid),
    };
    let mut attached = Vec::new();
    for (controller, sc) in storage.children("vbox:StorageController").enumerate() {
        for device in sc.children("vbox:AttachedDevice") {
            if device.children("vbox:HostDrive").next().is_some() {
                return Err(Error::Invalid);
            }
            match device.attr("type") {
                Some("HardDisk") => {
                    let id = attr_uuid(one(device, "vbox:Image")?, "uuid")?;
                    let port = device.attr("port").unwrap_or("0").parse::<u16>().map_err(|_| Error::Invalid)?;
                    let unit = device.attr("device").unwrap_or("0").parse::<u16>().map_err(|_| Error::Invalid)?;
                    let file = registered.remove(&id).ok_or(Error::Invalid)?;
                    if attached.iter().any(|&(c, p, u, _)| (c, p, u) == (controller, port, unit)) {
                        return Err(Error::Invalid);
                    }
                    attached.push((controller, port, unit, file));
                }
                Some("DVD" | "Floppy") if device.children("vbox:Image").next().is_none() => {}
                _ => return Err(Error::Invalid),
            }
        }
    }
    if attached.is_empty() || !registered.is_empty() {
        return Err(Error::Invalid);
    }
    if attached.iter().any(|(controller, _, _, _)| *controller != attached[0].0) {
        return Err(Error::MultipleControllers);
    }
    attached.sort_unstable_by_key(|&(controller, port, unit, _)| (controller, port, unit));
    Ok(attached.into_iter().map(|(_, _, _, file)| file.to_owned()).collect())
}

fn snapshot_media(node: &El, parent: Option<([u8; 16], MediumFormat)>, tree_count: &mut usize, out: &mut Vec<Medium>) -> Result<(), Error> {
    if *tree_count > SNAPSHOT_LIMIT
        || out.len() >= MAX_DISKS * (SNAPSHOT_LIMIT + 1)
        || node.children("vbox:Property").next().is_some()
        || node.attr("type").is_some_and(|kind| kind != "Normal")
        || node.attr("autoReset").is_some_and(|value| value != "false")
    {
        return Err(Error::UnsupportedSnapshot);
    }
    let format = match node.attr("format") {
        Some(kind) if kind.eq_ignore_ascii_case("VDI") => MediumFormat::Vdi,
        Some(kind) if kind.eq_ignore_ascii_case("VHD") => MediumFormat::Vhd,
        Some(kind) if kind.eq_ignore_ascii_case("VMDK") => MediumFormat::Vmdk,
        _ => return Err(Error::UnsupportedSnapshot),
    };
    if parent.is_some_and(|(_, parent_format)| parent_format != format) {
        return Err(Error::UnsupportedSnapshot);
    }
    let file = node.attr("location").ok_or(Error::Invalid)?;
    let leaf = if parent.is_some() { file.strip_prefix("Snapshots/").or_else(|| file.strip_prefix("Snapshots\\")).unwrap_or(file) } else { file };
    if !is_safe_local_filename(leaf) {
        return Err(Error::UnsupportedSnapshot);
    }
    let expected_ext = match format {
        MediumFormat::Vdi => "vdi",
        MediumFormat::Vhd => "vhd",
        MediumFormat::Vmdk => "vmdk",
    };
    if !leaf.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case(expected_ext)) {
        return Err(Error::UnsupportedSnapshot);
    }
    let path = if leaf == file { file.to_owned() } else { format!("Snapshots/{leaf}") };
    let id = attr_uuid(node, "uuid")?;
    if out.iter().any(|m| m.id == id || m.file.eq_ignore_ascii_case(&path)) {
        return Err(Error::Invalid);
    }
    *tree_count += 1;
    out.push(Medium { id, parent: parent.map(|(pid, _)| pid), file: path, format });
    for child in node.children("vbox:HardDisk") {
        snapshot_media(child, Some((id, format)), tree_count, out)?;
    }
    Ok(())
}

type Slot = (String, u16, u16, [u8; 16]);

fn snapshot_attachments(node: &El, hardware: &El) -> Result<Vec<Slot>, Error> {
    let storage = match (optional(node, "vbox:StorageControllers")?, optional(hardware, "vbox:StorageControllers")?) {
        (Some(storage), None) | (None, Some(storage)) => storage,
        _ => return Err(Error::UnsupportedSnapshot),
    };
    let mut attached: Vec<(usize, Slot)> = Vec::new();
    for (controller_idx, sc) in storage.children("vbox:StorageController").enumerate() {
        for device in sc.children("vbox:AttachedDevice") {
            if device.children("vbox:HostDrive").next().is_some() {
                return Err(Error::UnsupportedSnapshot);
            }
            match device.attr("type") {
                Some("HardDisk") => {
                    let controller = sc.attr("name").or(sc.attr("type")).ok_or(Error::Invalid)?.to_owned();
                    let port = device.attr("port").unwrap_or("0").parse::<u16>().map_err(|_| Error::Invalid)?;
                    let unit = device.attr("device").unwrap_or("0").parse::<u16>().map_err(|_| Error::Invalid)?;
                    let id = attr_uuid(one(device, "vbox:Image")?, "uuid")?;
                    if attached.iter().any(|&(c, (_, p, u, _))| (c, p, u) == (controller_idx, port, unit)) {
                        return Err(Error::Invalid);
                    }
                    attached.push((controller_idx, (controller, port, unit, id)));
                    if attached.len() > MAX_DISKS {
                        return Err(Error::TooManyDisks { max: MAX_DISKS });
                    }
                }
                Some("DVD" | "Floppy") if device.children("vbox:Image").next().is_none() => {}
                _ => return Err(Error::UnsupportedSnapshot),
            }
        }
    }
    if attached.is_empty() {
        return Err(Error::UnsupportedSnapshot);
    }
    if attached.iter().any(|(c, _)| *c != attached[0].0) {
        return Err(Error::MultipleControllers);
    }
    attached.sort_unstable_by_key(|&(c, (_, port, unit, _))| (c, port, unit));
    Ok(attached.into_iter().map(|(_, slot)| slot).collect())
}

fn snapshot_nodes(
    node: &El,
    parent: Option<&Snapshot>,
    slots: &[Slot],
    media: &[Medium],
    profile: (Firmware, Option<Architecture>),
    out: &mut Vec<Snapshot>,
) -> Result<(), Error> {
    if out.len() >= SNAPSHOT_LIMIT
        || ["stateFile", "stateKeyId", "stateKeyStore"].into_iter().any(|key| node.attr(key).is_some_and(|v| !v.is_empty()))
    {
        return Err(Error::UnsupportedSnapshot);
    }
    let id = attr_uuid(node, "uuid")?;
    let name = node.attr("name").ok_or(Error::Invalid)?.to_owned();
    if name.trim().is_empty() || name.chars().any(char::is_control) || out.iter().any(|s| s.id == id || s.name.eq_ignore_ascii_case(&name)) {
        return Err(Error::InvalidSnapshotName);
    }
    let hardware = one(node, "vbox:Hardware")?;
    let firmware = match optional(hardware, "vbox:Firmware")?.and_then(|f| f.attr("type")) {
        None | Some("BIOS") => Firmware::Bios,
        Some("EFI" | "EFI64") => Firmware::Uefi,
        _ => return Err(Error::UnsupportedSnapshot),
    };
    let platform = optional(node, "vbox:Platform")?;
    let architecture = match platform.and_then(|p| p.attr("architecture")) {
        Some(value) if value.eq_ignore_ascii_case("ARM") => Some(Architecture::Aarch64),
        Some(value) if value.eq_ignore_ascii_case("x86") => None,
        None => None,
        _ => return Err(Error::UnsupportedSnapshot),
    };
    if (firmware, architecture) != profile {
        return Err(Error::UnsupportedSnapshot);
    }
    let cpus = optional(platform.unwrap_or(hardware), "vbox:CPU")?
        .and_then(|cpu| cpu.attr("count"))
        .unwrap_or("1")
        .parse::<u16>()
        .ok()
        .filter(|n| (1..=1024).contains(n))
        .ok_or(Error::Invalid)?;
    let memory_mib = one(hardware, "vbox:Memory")?
        .attr("RAMSize")
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|n| (4..=16_777_216).contains(n))
        .ok_or(Error::Invalid)?;
    let state = snapshot_attachments(node, hardware)?;
    if state.len() != slots.len() || state.iter().zip(slots).any(|((c1, p1, u1, _), (c2, p2, u2, _))| (c1, p1, u1) != (c2, p2, u2)) {
        return Err(Error::SnapshotTopologyChanged);
    }
    let mut snap_media = Vec::with_capacity(state.len());
    for (index, (_, _, _, medium_id)) in state.iter().enumerate() {
        let medium = media.iter().find(|m| m.id == *medium_id).ok_or(Error::Invalid)?;
        if medium.parent != parent.map(|p| p.media[index]) {
            return Err(Error::UnsupportedSnapshot);
        }
        snap_media.push(medium.id);
    }
    let snapshot = Snapshot { id, name, parent: parent.map(|p| p.name.clone()), media: snap_media, cpus, memory_mib };
    out.push(snapshot.clone());
    if let Some(children) = optional(node, "vbox:Snapshots")? {
        for child in children.children("vbox:Snapshot") {
            snapshot_nodes(child, Some(&snapshot), slots, media, profile, out)?;
        }
    }
    Ok(())
}

fn cold_snapshots(machine: &El, hardware: &El, registry: &El, profile: (Firmware, Option<Architecture>)) -> Result<ColdSnapshots, Error> {
    if machine.attr("snapshotFolder").is_some_and(|folder| folder != "Snapshots") {
        return Err(Error::UnsupportedSnapshot);
    }
    let mut media = Vec::new();
    let mut root_disks = 0usize;
    for disk in registry.children("vbox:HardDisk") {
        root_disks += 1;
        if root_disks > MAX_DISKS {
            return Err(Error::TooManyDisks { max: MAX_DISKS });
        }
        let mut tree_count = 0usize;
        snapshot_media(disk, None, &mut tree_count, &mut media)?;
    }
    if root_disks == 0 {
        return Err(Error::UnsupportedSnapshot);
    }
    let slots = snapshot_attachments(machine, hardware)?;
    if slots.len() != root_disks {
        return Err(Error::UnsupportedSnapshot);
    }
    let current_snapshot = attr_uuid(machine, "currentSnapshot")?;
    let mut snapshots = Vec::new();
    snapshot_nodes(one(machine, "vbox:Snapshot")?, None, &slots, &media, profile, &mut snapshots)?;
    if snapshots.len() != machine.find_all("vbox:Snapshot").count() {
        return Err(Error::Invalid);
    }
    let parent = snapshots.iter().find(|s| s.id == current_snapshot).ok_or(Error::Invalid)?;
    let mut current = Vec::with_capacity(slots.len());
    for (index, (_, _, _, medium_id)) in slots.iter().enumerate() {
        let medium = media.iter().find(|m| m.id == *medium_id).ok_or(Error::Invalid)?;
        if medium.parent != Some(parent.media[index]) {
            return Err(Error::UnsupportedSnapshot);
        }
        current.push(medium.id);
    }
    let used: HashSet<_> = snapshots.iter().flat_map(|s| s.media.iter().copied()).chain(current.iter().copied()).collect();
    if used.len() != media.len() || used.len() != (snapshots.len() + 1) * slots.len() {
        return Err(Error::UnsupportedSnapshot);
    }
    Ok(ColdSnapshots { current, current_parent: parent.name.clone(), media, snapshots })
}

/// Read metadata for one cold VirtualBox `.vbox` machine without opening any disk files.
pub fn read_machine(input: impl Read) -> Result<Machine, Error> {
    let mut bytes = Vec::new();
    input.take((MAX_XML_BYTES + 1) as u64).read_to_end(&mut bytes)?;
    let mut options = Options::canonical(&NS).strict().with_limits(Limits {
        max_input: MAX_XML_BYTES,
        max_depth: 2 * SNAPSHOT_LIMIT + 16,
        max_nodes: 40_000,
        max_elements: 20_000,
        max_attrs: 128,
        max_attrs_total: 40_000,
    });
    options.doctype = Doctype::Reject;
    let xml = options.parse(&bytes).map_err(|error| Error::Xml(error.to_string()))?;
    let minor: u8 = xml
        .attr("version")
        .and_then(|s| s.split('-').next())
        .and_then(|s| s.strip_prefix("1."))
        .and_then(|s| s.parse().ok())
        .filter(|n| (14..=22).contains(n))
        .ok_or(Error::Invalid)?;
    if !xml.is("vbox:VirtualBox") {
        return Err(Error::Invalid);
    }
    let machine = one(&xml, "vbox:Machine")?;
    if ["stateFile", "stateKeyId", "stateKeyStore"].into_iter().any(|key| machine.attr(key).is_some_and(|v| !v.is_empty())) {
        return Err(Error::SavedOrEncryptedState);
    }
    let name = machine.attr("name").filter(|v| !v.trim().is_empty()).ok_or(Error::Invalid)?;
    let hardware = one(machine, "vbox:Hardware")?;
    let platform = optional(machine, "vbox:Platform")?;
    let architecture = match platform.and_then(|p| p.attr("architecture")) {
        Some(value) if value.eq_ignore_ascii_case("ARM") => Some(Architecture::Aarch64),
        Some(value) if value.eq_ignore_ascii_case("x86") => None,
        None if minor < 20 && platform.is_none() => None,
        _ => return Err(Error::UnsupportedArchitecture),
    };
    let guest = machine
        .attr("OSType")
        .filter(|s| !s.is_empty() && s.trim() == *s && s.chars().count() <= 80 && !s.chars().any(char::is_control))
        .map(str::to_owned);
    let cpus = optional(platform.unwrap_or(hardware), "vbox:CPU")?
        .and_then(|cpu| cpu.attr("count"))
        .unwrap_or("1")
        .parse::<u16>()
        .ok()
        .filter(|n| (1..=1024).contains(n))
        .ok_or(Error::Invalid)?;
    let memory_mib = one(hardware, "vbox:Memory")?
        .attr("RAMSize")
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|n| (4..=16_777_216).contains(n))
        .ok_or(Error::Invalid)?;
    let firmware = match optional(hardware, "vbox:Firmware")?.and_then(|f| f.attr("type")) {
        None | Some("BIOS") => Firmware::Bios,
        Some("EFI" | "EFI64") => Firmware::Uefi,
        _ => return Err(Error::UnsupportedFirmware),
    };
    if architecture == Some(Architecture::Aarch64) && firmware != Firmware::Uefi {
        return Err(Error::Arm64RequiresUefi);
    }
    let registry = one(one(machine, "vbox:MediaRegistry")?, "vbox:HardDisks")?;
    if machine.attr("currentSnapshot").is_some_and(|v| !v.is_empty()) || machine.find_all("vbox:Snapshot").next().is_some() {
        let snapshots = cold_snapshots(machine, hardware, registry, (firmware, architecture))?;
        let files = snapshots
            .current
            .iter()
            .map(|id| Ok(snapshots.media.iter().find(|m| m.id == *id).ok_or(Error::Invalid)?.file.clone()))
            .collect::<Result<Vec<_>, Error>>()?;
        return Ok(Machine { name: name.to_owned(), architecture, guest, cpus, memory_mib, firmware, files, snapshots: Some(snapshots) });
    }
    let files = parse_standalone_disks(machine, hardware, registry)?;
    Ok(Machine { name: name.to_owned(), architecture, guest, cpus, memory_mib, firmware, files, snapshots: None })
}

#[cfg(test)]
mod tests {
    use super::{Architecture, Firmware, MediumFormat, SNAPSHOT_LIMIT, parse_uuid, read_machine};

    const SAMPLE: &str = r#"<?xml version="1.0"?>
<!-- Synthetic fixture based on the Oracle settings XML layout; not a VirtualBox export. -->
<VirtualBox xmlns="http://www.innotek.de/VirtualBox-settings" version="1.20-linux">
  <Machine name="Legacy VM">
    <MediaRegistry>
      <HardDisks>
        <HardDisk uuid="{e416031d-fdfb-4d8f-a346-0b425ddd1269}" location="Old Disk.vdi" format="VDI" type="Normal"/>
      </HardDisks>
    </MediaRegistry>
    <Platform architecture="x86"><CPU count="3"/><x86><CPU/></x86></Platform>
    <Hardware><Memory RAMSize="3072"/><Firmware type="EFI"/></Hardware>
    <StorageControllers>
      <StorageController type="AHCI">
        <AttachedDevice type="HardDisk"><Image uuid="{e416031d-fdfb-4d8f-a346-0b425ddd1269}"/></AttachedDevice>
        <AttachedDevice type="DVD"/>
      </StorageController>
    </StorageControllers>
  </Machine>
</VirtualBox>"#;

    #[test]
    fn reads_modern_and_legacy_known_settings() {
        let vm = read_machine(SAMPLE.as_bytes()).unwrap();
        assert_eq!(
            (vm.name.as_str(), vm.files[0].as_str(), vm.cpus, vm.memory_mib, vm.firmware),
            ("Legacy VM", "Old Disk.vdi", 3, 3072, Firmware::Uefi)
        );
        let legacy = SAMPLE
            .replace("1.20-linux", "1.14-linux")
            .replace(r#"<Platform architecture="x86"><CPU count="3"/><x86><CPU/></x86></Platform>"#, "")
            .replace("<Hardware>", "<Hardware><CPU/>")
            .replace(r#"<Firmware type="EFI"/>"#, "");
        let m = read_machine(legacy.as_bytes()).unwrap();
        assert_eq!((m.cpus, m.firmware), (1, Firmware::Bios));
        let current = SAMPLE.replace("http://www.innotek.de/VirtualBox-settings", "http://www.virtualbox.org/");
        assert_eq!(read_machine(current.as_bytes()).unwrap().name, "Legacy VM");
        assert!(read_machine(SAMPLE.replace("innotek.de", "example.invalid").as_bytes()).is_err());
    }

    #[test]
    fn reads_arm64_platform_and_guest_hint_without_guessing_x86_bitness() {
        let arm = SAMPLE
            .replace(r#"architecture="x86""#, r#"architecture="ARM""#)
            .replace("<x86>", "<arm>")
            .replace("</x86>", "</arm>")
            .replace("<Machine name=", "<Machine OSType=\"Windows11_arm64\" name=");
        let vm = read_machine(arm.as_bytes()).unwrap();
        assert_eq!(vm.architecture, Some(Architecture::Aarch64));
        assert_eq!(vm.guest.as_deref(), Some("Windows11_arm64"));
        assert_eq!(vm.firmware, Firmware::Uefi);
        assert!(read_machine(arm.replace(r#"type="EFI""#, r#"type="BIOS""#).as_bytes()).is_err());
        assert_eq!(read_machine(SAMPLE.as_bytes()).unwrap().architecture, None);
    }

    #[test]
    fn follows_attached_disk_slots_not_media_registry_order() {
        let second_uuid = "{64b16922-aa4a-4e9e-a659-0f9429511c1a}";
        let xml = SAMPLE
            .replace("</HardDisks>", &format!(r#"<HardDisk uuid="{second_uuid}" location="Data.vhd" format="VHD" type="Normal"/></HardDisks>"#))
            .replace(r#"<AttachedDevice type="HardDisk">"#, r#"<AttachedDevice type="HardDisk" port="2" device="0">"#)
            .replace(
                "</StorageController>",
                &format!(r#"<AttachedDevice type="HardDisk" port="0" device="0"><Image uuid="{second_uuid}"/></AttachedDevice></StorageController>"#),
            );
        let vm = read_machine(xml.as_bytes()).unwrap();
        assert_eq!(vm.files, ["Data.vhd", "Old Disk.vdi"]);
        assert!(read_machine(xml.replace("port=\"2\"", "port=\"0\"").as_bytes()).is_err());
    }

    #[test]
    fn rejects_nonlocal_unmatched_and_non_cold_inputs() {
        for (before, after) in [
            ("Old Disk.vdi", "../disk.vdi"),
            ("Old Disk.vdi", "/tmp/disk.vdi"),
            ("Old Disk.vdi", "https://example.invalid/disk.vdi"),
            ("Old Disk.vdi", "C:\\disk.vdi"),
            ("architecture=\"x86\"", "architecture=\"unknown\""),
            ("<Machine", "<Machine stateFile=\"saved.sav\""),
            ("</Hardware>", "<Snapshot/></Hardware>"),
            ("format=\"VDI\"", "format=\"RAW\""),
            ("type=\"Normal\"/>", "type=\"Normal\"><HardDisk/></HardDisk>"),
            ("type=\"DVD\"/>", "type=\"DVD\"><HostDrive src=\"/dev/dvd\"/></AttachedDevice>"),
            ("<Image uuid=\"{e416031d", "<Image uuid=\"{f416031d"),
        ] {
            assert!(read_machine(SAMPLE.replace(before, after).as_bytes()).is_err(), "{after}");
        }
    }

    #[test]
    fn cold_disk_tree_keeps_current_parent_and_refuses_bad_checkpoints() {
        const BASE: &str = "{00000000-0000-0000-0000-000000000001}";
        const CHILD: &str = "{00000000-0000-0000-0000-000000000002}";
        const SNAP: &str = "{00000000-0000-0000-0000-000000000003}";
        let storage = |id| {
            format!(
                r#"<StorageControllers><StorageController name="SATA"><AttachedDevice type="HardDisk" port="0" device="0"><Image uuid="{id}"/></AttachedDevice></StorageController></StorageControllers>"#
            )
        };
        let fixture = format!(
            r#"<VirtualBox xmlns="http://www.virtualbox.org/" version="1.20-linux"><Machine name="Tree" currentSnapshot="{SNAP}"><MediaRegistry><HardDisks><HardDisk uuid="{BASE}" location="base.vdi" format="VDI"><HardDisk uuid="{CHILD}" location="Snapshots/child.vdi" format="VDI"/></HardDisk></HardDisks></MediaRegistry><Platform architecture="x86"><CPU count="2"/></Platform><Hardware><Memory RAMSize="1024"/></Hardware>{}<Snapshot name="Root" uuid="{SNAP}"><Hardware><CPU count="2"/><Memory RAMSize="1024"/></Hardware>{}</Snapshot></Machine></VirtualBox>"#,
            storage(CHILD),
            storage(BASE)
        );
        let plan = read_machine(fixture.as_bytes()).unwrap().snapshots.unwrap();
        assert_eq!(plan.current_parent, "Root");
        assert_eq!(plan.snapshots[0].parent, None);
        assert_eq!(plan.media[1].parent, Some(parse_uuid(BASE).unwrap()));
        let arm =
            fixture.replace("architecture=\"x86\"", "architecture=\"ARM\"").replace("<Hardware>", "<Hardware><Firmware type=\"EFI\"/>").replace(
                "<Hardware><Firmware type=\"EFI\"/><CPU count=\"2\"/>",
                "<Platform architecture=\"ARM\"><CPU count=\"2\"/></Platform><Hardware><Firmware type=\"EFI\"/>",
            );
        let parsed = read_machine(arm.as_bytes()).unwrap();
        assert_eq!(parsed.architecture, Some(Architecture::Aarch64));
        assert_eq!(parsed.firmware, Firmware::Uefi);
        assert!(parsed.snapshots.is_some());
        assert!(read_machine(arm.replacen("type=\"EFI\"", "type=\"BIOS\"", 1).as_bytes()).is_err());
        assert!(read_machine(arm.replacen("architecture=\"ARM\"", "architecture=\"x86\"", 1).as_bytes()).is_err());
        for bad in [
            fixture.replace("Snapshots/child.vdi", "../child.vdi"),
            fixture.replace("<Snapshot ", "<Snapshot stateFile=\"online.sav\" "),
            fixture.replacen("RAMSize=\"1024\"", "RAMSize=\"0\"", 1),
            fixture.replace("currentSnapshot", "unknownSnapshot"),
        ] {
            assert!(read_machine(bad.as_bytes()).is_err(), "{bad}");
        }
        let varied = fixture.replacen(r#"<CPU count="2"/><Memory RAMSize="1024"/>"#, r#"<CPU count="1"/><Memory RAMSize="512"/>"#, 1);
        let varied_plan = read_machine(varied.as_bytes()).unwrap().snapshots.unwrap();
        assert_eq!((varied_plan.snapshots[0].cpus, varied_plan.snapshots[0].memory_mib), (1, 512));
    }

    #[test]
    fn multi_disk_branched_cold_snapshots_follow_slot_order_and_refuse_topology_changes() {
        const S_ROOT: &str = "{00000000-0000-0000-0000-000000000011}";
        const S_A: &str = "{00000000-0000-0000-0000-000000000012}";
        const S_B: &str = "{00000000-0000-0000-0000-000000000013}";
        const S_CUR: &str = "{00000000-0000-0000-0000-000000000014}";
        const D_ROOT: &str = "{00000000-0000-0000-0000-000000000021}";
        const D_A: &str = "{00000000-0000-0000-0000-000000000022}";
        const D_B: &str = "{00000000-0000-0000-0000-000000000023}";
        const D_CUR: &str = "{00000000-0000-0000-0000-000000000024}";
        const SNAP_ROOT: &str = "{00000000-0000-0000-0000-000000000031}";
        const SNAP_A: &str = "{00000000-0000-0000-0000-000000000032}";
        const SNAP_B: &str = "{00000000-0000-0000-0000-000000000033}";
        let attach = |sys, data| {
            format!(
                r#"<StorageControllers><StorageController name="SATA"><AttachedDevice type="HardDisk" port="2" device="0"><Image uuid="{data}"/></AttachedDevice><AttachedDevice type="HardDisk" port="0" device="0"><Image uuid="{sys}"/></AttachedDevice></StorageController></StorageControllers>"#
            )
        };
        let xml = format!(
            r#"<VirtualBox xmlns="http://www.virtualbox.org/" version="1.20-linux"><Machine name="Multi" currentSnapshot="{SNAP_B}"><MediaRegistry><HardDisks><HardDisk uuid="{D_ROOT}" location="data.vdi" format="VDI"><HardDisk uuid="{D_A}" location="Snapshots/da.vdi" format="VDI"/><HardDisk uuid="{D_B}" location="Snapshots/db.vdi" format="VDI"><HardDisk uuid="{D_CUR}" location="Snapshots/dcur.vdi" format="VDI"/></HardDisk></HardDisk><HardDisk uuid="{S_ROOT}" location="sys.vdi" format="VDI"><HardDisk uuid="{S_A}" location="Snapshots/sa.vdi" format="VDI"/><HardDisk uuid="{S_B}" location="Snapshots/sb.vdi" format="VDI"><HardDisk uuid="{S_CUR}" location="Snapshots/scur.vdi" format="VDI"/></HardDisk></HardDisk></HardDisks></MediaRegistry><Platform architecture="x86"><CPU count="2"/></Platform><Hardware><Memory RAMSize="1536"/></Hardware>{}<Snapshot name="Root" uuid="{SNAP_ROOT}"><Hardware><CPU count="1"/><Memory RAMSize="512"/></Hardware>{}<Snapshots><Snapshot name="BranchA" uuid="{SNAP_A}"><Hardware><CPU count="2"/><Memory RAMSize="1024"/></Hardware>{}</Snapshot><Snapshot name="BranchB" uuid="{SNAP_B}"><Hardware><CPU count="4"/><Memory RAMSize="2048"/></Hardware>{}</Snapshot></Snapshots></Snapshot></Machine></VirtualBox>"#,
            attach(S_CUR, D_CUR),
            attach(S_ROOT, D_ROOT),
            attach(S_A, D_A),
            attach(S_B, D_B),
        );
        let parsed = read_machine(xml.as_bytes()).unwrap();
        assert_eq!(parsed.files, ["Snapshots/scur.vdi", "Snapshots/dcur.vdi"]);
        let plan = parsed.snapshots.unwrap();
        assert_eq!(plan.current_parent, "BranchB");
        assert_eq!(plan.current, [parse_uuid(S_CUR).unwrap(), parse_uuid(D_CUR).unwrap()]);
        assert_eq!(plan.snapshots.len(), 3);
        assert_eq!((plan.snapshots[0].name.as_str(), plan.snapshots[0].cpus, plan.snapshots[0].memory_mib), ("Root", 1, 512));
        assert_eq!((plan.snapshots[1].name.as_str(), plan.snapshots[1].parent.as_deref(), plan.snapshots[1].cpus), ("BranchA", Some("Root"), 2));
        assert_eq!(
            (plan.snapshots[2].name.as_str(), plan.snapshots[2].parent.as_deref(), plan.snapshots[2].memory_mib),
            ("BranchB", Some("Root"), 2048)
        );
        assert!(read_machine(xml.replacen(r#"port="2""#, r#"port="3""#, 1).as_bytes()).is_err());
        let split_ctrl = xml.replace(
            &format!(r#"<AttachedDevice type="HardDisk" port="2" device="0"><Image uuid="{D_CUR}"/></AttachedDevice>"#),
            &format!(r#"</StorageController><StorageController name="IDE"><AttachedDevice type="HardDisk" port="0" device="0"><Image uuid="{D_CUR}"/></AttachedDevice>"#),
        );
        assert!(read_machine(split_ctrl.as_bytes()).is_err());
    }

    #[test]
    fn linear_snapshot_history_reaches_the_thirty_two_checkpoint_limit() {
        let make_chain = |count: usize| -> String {
            let uuid = |prefix: u8, idx: usize| format!("{{00000000-0000-0000-00{prefix:02x}-{idx:012x}}}");
            let mut media = String::new();
            for i in 0..=count {
                let loc = if i == 0 { "disk.vdi".to_owned() } else { format!("Snapshots/d{i}.vdi") };
                media.push_str(&format!(r#"<HardDisk uuid="{}" location="{loc}" format="VDI">"#, uuid(1, i + 1)));
            }
            for _ in 0..=count {
                media.push_str("</HardDisk>");
            }
            let attach = |disk_id: String| {
                format!(
                    r#"<StorageControllers><StorageController name="SATA"><AttachedDevice type="HardDisk" port="0" device="0"><Image uuid="{disk_id}"/></AttachedDevice></StorageController></StorageControllers>"#
                )
            };
            let mut snaps = String::new();
            for i in 0..count {
                let name = format!("S{}", i + 1);
                snaps.push_str(&format!(
                    r#"<Snapshot name="{name}" uuid="{}"><Hardware><CPU count="1"/><Memory RAMSize="512"/></Hardware>{}"#,
                    uuid(2, i + 1),
                    attach(uuid(1, i + 1)),
                ));
                if i + 1 < count {
                    snaps.push_str("<Snapshots>");
                }
            }
            for i in (0..count).rev() {
                if i + 1 < count {
                    snaps.push_str("</Snapshots>");
                }
                snaps.push_str("</Snapshot>");
            }
            format!(
                r#"<VirtualBox xmlns="http://www.virtualbox.org/" version="1.20-linux"><Machine name="Deep" currentSnapshot="{}"><MediaRegistry><HardDisks>{media}</HardDisks></MediaRegistry><Platform architecture="x86"><CPU count="1"/></Platform><Hardware><Memory RAMSize="512"/></Hardware>{}{snaps}</Machine></VirtualBox>"#,
                uuid(2, count),
                attach(uuid(1, count + 1)),
            )
        };
        let max_valid = read_machine(make_chain(SNAPSHOT_LIMIT).as_bytes()).unwrap();
        let plan = max_valid.snapshots.unwrap();
        assert_eq!(plan.snapshots.len(), SNAPSHOT_LIMIT);
        assert_eq!(plan.current_parent, format!("S{SNAPSHOT_LIMIT}"));
        assert!(read_machine(make_chain(SNAPSHOT_LIMIT + 1).as_bytes()).is_err());
    }

    #[test]
    fn cold_vhd_and_mixed_slot_snapshot_trees_are_accepted_while_mixed_chain_formats_are_refused() {
        const S_BASE: &str = "{00000000-0000-0000-0000-000000000401}";
        const S_CUR: &str = "{00000000-0000-0000-0000-000000000402}";
        const D_BASE: &str = "{00000000-0000-0000-0000-000000000403}";
        const D_CUR: &str = "{00000000-0000-0000-0000-000000000404}";
        const SNAP: &str = "{00000000-0000-0000-0000-000000000405}";
        let attach = |sys, data| {
            format!(
                r#"<StorageControllers><StorageController name="SATA"><AttachedDevice type="HardDisk" port="0" device="0"><Image uuid="{sys}"/></AttachedDevice><AttachedDevice type="HardDisk" port="1" device="0"><Image uuid="{data}"/></AttachedDevice></StorageController></StorageControllers>"#
            )
        };
        let xml = format!(
            r#"<VirtualBox xmlns="http://www.virtualbox.org/" version="1.20-linux"><Machine name="VHD Tree" currentSnapshot="{SNAP}"><MediaRegistry><HardDisks><HardDisk uuid="{S_BASE}" location="sys.vhd" format="VHD"><HardDisk uuid="{S_CUR}" location="Snapshots/sys-cur.vhd" format="VHD"/></HardDisk><HardDisk uuid="{D_BASE}" location="data.vdi" format="VDI"><HardDisk uuid="{D_CUR}" location="Snapshots/data-cur.vdi" format="VDI"/></HardDisk></HardDisks></MediaRegistry><Platform architecture="x86"><CPU count="2"/></Platform><Hardware><Memory RAMSize="1024"/></Hardware>{}<Snapshot name="Root" uuid="{SNAP}"><Hardware><CPU count="2"/><Memory RAMSize="1024"/></Hardware>{}</Snapshot></Machine></VirtualBox>"#,
            attach(S_CUR, D_CUR),
            attach(S_BASE, D_BASE),
        );
        let parsed = read_machine(xml.as_bytes()).unwrap();
        let plan = parsed.snapshots.unwrap();
        let fmt = |id: &str| plan.media.iter().find(|m| m.id == parse_uuid(id).unwrap()).unwrap().format;
        assert_eq!(fmt(S_BASE), MediumFormat::Vhd);
        assert_eq!(fmt(S_CUR), MediumFormat::Vhd);
        assert_eq!(fmt(D_BASE), MediumFormat::Vdi);
        assert_eq!(fmt(D_CUR), MediumFormat::Vdi);
        assert!(
            read_machine(
                xml.replace(r#"location="Snapshots/sys-cur.vhd" format="VHD""#, r#"location="Snapshots/sys-cur.vdi" format="VDI""#).as_bytes()
            )
            .is_err()
        );
        assert!(read_machine(xml.replace(r#"location="Snapshots/sys-cur.vhd""#, r#"location="Snapshots/sys-cur.vdi""#).as_bytes()).is_err());

        let vmdk_xml = xml
            .replace(r#"location="sys.vhd" format="VHD""#, r#"location="sys.vmdk" format="VMDK""#)
            .replace(r#"location="Snapshots/sys-cur.vhd" format="VHD""#, r#"location="Snapshots/sys-cur.vmdk" format="VMDK""#);
        let parsed_vmdk = read_machine(vmdk_xml.as_bytes()).unwrap().snapshots.unwrap();
        let vmdk_fmt = |id: &str| parsed_vmdk.media.iter().find(|m| m.id == parse_uuid(id).unwrap()).unwrap().format;
        assert_eq!(vmdk_fmt(S_BASE), MediumFormat::Vmdk);
        assert_eq!(vmdk_fmt(S_CUR), MediumFormat::Vmdk);
        assert_eq!(vmdk_fmt(D_BASE), MediumFormat::Vdi);
        assert!(
            read_machine(
                vmdk_xml.replace(r#"location="Snapshots/sys-cur.vmdk" format="VMDK""#, r#"location="Snapshots/sys-cur.vdi" format="VDI""#).as_bytes()
            )
            .is_err()
        );
    }
}
