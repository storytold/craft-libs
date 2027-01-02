//! Parser for cold UTM (`.utm`) virtual machine `config.plist` definitions.
//!
//! Copyright (c) 2026 BoxCraft contributors.
//! Licensed under MIT OR Apache-2.0.
//!
//! Reads XML or binary Apple property-list configurations from UTM bundles into validated
//! metadata and local `Data/` disk references without opening disk files or following paths
//! outside the bundle.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use craft_plist::{Limits, Value};
use std::collections::HashSet;
use std::io::{self, Read};

/// Maximum `config.plist` size read by [`read_config`] and [`parse_config`] (1 MiB).
pub const MAX_PLIST_BYTES: usize = 1024 * 1024;

/// Maximum local disk images accepted in a single UTM machine definition.
pub const MAX_DISKS: usize = 4;

/// Maximum length of a sanitized machine name in Unicode scalar values.
const MAX_NAME_CHARS: usize = 80;

/// Maximum length of a single disk filename inside `Data/`.
const MAX_FILENAME_BYTES: usize = 255;

/// Default memory size in MiB when `System.MemorySize` is omitted.
const DEFAULT_MEMORY_MIB: u32 = 2048;

/// UTM virtualization backend declared by `Backend`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Backend {
    Qemu,
    Apple,
}

/// Guest CPU architecture declared by `System.Architecture`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Architecture {
    X86,
    X86_64,
    Aarch64,
}

/// Guest firmware mode inferred from `QEMU.UEFIBoot` and the architecture for the QEMU backend.
///
/// The Apple backend always reports [`Firmware::Uefi`], including macOS guests (which start from
/// the macOS boot loader) and Linux guests with `System.Boot.UEFIBoot` false; callers must check
/// [`Machine::operating_system`] and [`Machine::direct_kernel_boot`] for those.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Firmware {
    Bios,
    Uefi,
}

/// Supported local virtual disk formats referenced under `Data/`.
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

    fn from_filename(name: &str) -> Option<Self> {
        let (_, ext) = name.rsplit_once('.')?;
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

/// One validated local disk image stored inside the bundle's `Data/` directory.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DiskSpec {
    /// Safe single filename relative to `<bundle>.utm/Data/`.
    pub image_name: String,
    pub format: DiskFormat,
    /// Declared bus interface name when present (such as `VirtIO`, `NVMe`, `IDE`, `SCSI`).
    pub interface: Option<String>,
    pub read_only: bool,
}

/// Validated metadata and local disk list extracted from one UTM `config.plist`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Machine {
    pub name: String,
    pub backend: Backend,
    pub configuration_version: Option<u32>,
    pub architecture: Option<Architecture>,
    /// Firmware mode; always [`Firmware::Uefi`] for the Apple backend (see [`Firmware`]).
    pub firmware: Firmware,
    /// Explicit vCPU count when configured; `None` when UTM leaves CPU count automatic (`0`).
    pub cpus: Option<u16>,
    pub memory_mib: u32,
    /// Optional guest OS label inferred from `System.Boot.OperatingSystem` or `Information.Icon`,
    /// falling back to `Android` when the machine name contains `android` or `lineage`.
    pub guest: Option<String>,
    /// Raw `System.Boot.OperatingSystem` value when present (Apple backend, e.g. `"Linux"`, `"macOS"`).
    pub operating_system: Option<String>,
    /// True when the configuration references a direct Linux kernel boot rather than disk boot.
    pub direct_kernel_boot: bool,
    pub sound: bool,
    pub tpm: bool,
    pub disks: Vec<DiskSpec>,
}

/// Failure while reading or validating a UTM `config.plist`.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("UTM config.plist exceeds {limit} bytes")]
    TooLarge { limit: usize },
    #[error("invalid UTM config.plist: {0}")]
    InvalidPlist(String),
    #[error("UTM config.plist root must be a dictionary")]
    InvalidRoot,
    #[error("unsupported UTM configuration version {0}")]
    UnsupportedConfigurationVersion(i128),
    #[error("unsupported or missing UTM backend")]
    UnsupportedBackend,
    #[error("unsupported UTM architecture: {0}")]
    UnsupportedArchitecture(String),
    #[error("unsupported firmware setting for this UTM architecture")]
    UnsupportedFirmware,
    #[error("invalid UTM hardware value: {0}")]
    InvalidHardware(&'static str),
    #[error("invalid UTM machine name")]
    InvalidName,
    #[error("UTM drive image name must be a plain filename inside Data/ without paths or URLs")]
    UnsafeDiskLocation,
    #[error("unsupported UTM disk format for {0}")]
    UnsupportedDiskFormat(String),
    #[error("UTM configuration lists the same disk image more than once")]
    DuplicateDisk,
    #[error("UTM configuration has no importable disk images")]
    NoDisks,
    #[error("UTM configuration lists more than {max} disk images")]
    TooManyDisks { max: usize },
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Read and validate one UTM `config.plist` from `reader` (XML or binary property list).
pub fn read_config(reader: impl Read) -> Result<Machine, Error> {
    let mut bytes = Vec::new();
    let cap = (MAX_PLIST_BYTES as u64).saturating_add(1);
    reader.take(cap).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_PLIST_BYTES {
        return Err(Error::TooLarge { limit: MAX_PLIST_BYTES });
    }
    parse_config(&bytes)
}

/// Parse and validate one UTM `config.plist` byte slice (XML or binary property list).
pub fn parse_config(bytes: &[u8]) -> Result<Machine, Error> {
    if bytes.len() > MAX_PLIST_BYTES {
        return Err(Error::TooLarge { limit: MAX_PLIST_BYTES });
    }
    let limits = Limits {
        max_input_bytes: MAX_PLIST_BYTES,
        max_objects: 8_192,
        max_nodes: 8_192,
        max_depth: 32,
        max_expanded_bytes: MAX_PLIST_BYTES.saturating_mul(2),
    };
    let root = if bytes.starts_with(b"bplist") {
        craft_plist::parse_binary_with_limits(bytes, limits)
    } else {
        craft_plist::parse_xml_with_limits(bytes, limits)
    }
    .map_err(|err| Error::InvalidPlist(err.to_string()))?;

    if !matches!(root, Value::Dict(_)) {
        return Err(Error::InvalidRoot);
    }

    let configuration_version = match root.get("ConfigurationVersion") {
        None => None,
        Some(value) => {
            let raw = value.as_int().ok_or(Error::InvalidHardware("ConfigurationVersion must be an integer"))?;
            if !(1..=4).contains(&raw) {
                return Err(Error::UnsupportedConfigurationVersion(raw));
            }
            u32::try_from(raw).ok()
        }
    };

    let backend = match root.get("Backend").and_then(Value::as_str) {
        Some("QEMU") => Backend::Qemu,
        Some("Apple") => Backend::Apple,
        _ => return Err(Error::UnsupportedBackend),
    };

    let info = root.get("Information");
    let name = match info.and_then(|d| d.get("Name")).and_then(Value::as_str) {
        Some(raw) => sanitize_name(raw)?,
        None => "Imported UTM machine".to_owned(),
    };

    let system = root.get("System");
    let architecture_value = system.and_then(|d| d.get("Architecture"));
    if architecture_value.is_some_and(|value| value.as_str().is_none()) {
        return Err(Error::InvalidHardware("Architecture must be a string"));
    }
    let architecture = match architecture_value.and_then(Value::as_str) {
        Some(raw) if !raw.trim().is_empty() => Some(parse_architecture(raw)?),
        _ if backend == Backend::Apple => Some(Architecture::Aarch64),
        _ => None,
    };

    let cpus = match system.and_then(|d| d.get("CPUCount")) {
        None => None,
        Some(value) => {
            let raw = value.as_int().ok_or(Error::InvalidHardware("CPUCount must be an integer"))?;
            if raw == 0 {
                None
            } else if (1..=256).contains(&raw) {
                Some(u16::try_from(raw).map_err(|_| Error::InvalidHardware("CPUCount out of range"))?)
            } else {
                return Err(Error::InvalidHardware("CPUCount must be between 0 and 256"));
            }
        }
    };

    let memory_mib = match system.and_then(|d| d.get("MemorySize")) {
        None => DEFAULT_MEMORY_MIB,
        Some(value) => {
            let raw = value.as_int().ok_or(Error::InvalidHardware("MemorySize must be an integer"))?;
            if !(16..=1_048_576).contains(&raw) {
                return Err(Error::InvalidHardware("MemorySize must be between 16 and 1048576 MiB"));
            }
            u32::try_from(raw).map_err(|_| Error::InvalidHardware("MemorySize out of range"))?
        }
    };

    let qemu = root.get("QEMU");
    // UTM's Apple backend nests Boot inside System; there is no root-level Boot.
    let boot = system.and_then(|d| d.get("Boot"));
    let operating_system = boot
        .and_then(|d| d.get("OperatingSystem"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        .map(str::to_owned);

    let apple_efi = backend == Backend::Apple
        && boot.and_then(|d| d.get("UEFIBoot")).and_then(as_bool) == Some(true)
        && boot.and_then(|d| d.get("EfiVariableStoragePath")).and_then(Value::as_str).is_some_and(|path| !path.is_empty());
    let mut direct_kernel_boot = boot.and_then(|d| d.get("LinuxKernelPath")).and_then(Value::as_str).is_some_and(|path| !path.trim().is_empty());

    if backend == Backend::Apple
        && boot.and_then(|d| d.get("UEFIBoot")).and_then(as_bool) == Some(false)
        && operating_system.as_deref().is_some_and(|os| os.eq_ignore_ascii_case("linux"))
    {
        direct_kernel_boot = true;
    }

    let sound = match backend {
        Backend::Qemu => root.get("Sound").and_then(Value::as_array).is_some_and(|items| !items.is_empty()),
        Backend::Apple => root.get("Virtualization").and_then(|d| d.get("Audio")).and_then(as_bool).unwrap_or(false),
    };
    let tpm = qemu.and_then(|d| d.get("TPMDevice")).and_then(as_bool).unwrap_or(false);

    let icon = info.and_then(|d| d.get("Icon")).and_then(Value::as_str);
    let guest = infer_guest(operating_system.as_deref(), icon, &name);

    let mut disks = Vec::new();
    let mut seen = HashSet::new();
    let drives = match root.get("Drive") {
        None => &[][..],
        Some(value) => value.as_array().ok_or_else(|| Error::InvalidPlist("Drive must be an array".into()))?,
    };
    for drive in drives {
        if !matches!(drive, Value::Dict(_)) {
            return Err(Error::InvalidPlist("Drive entry must be a dictionary".into()));
        }
        let image_type = drive.get("ImageType").and_then(Value::as_str).map(str::trim);
        let read_only = drive.get("ReadOnly").and_then(as_bool).unwrap_or(false);
        let interface = drive
            .get("Interface")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
            .map(str::to_owned);

        if let Some(kind) = image_type {
            match kind.to_ascii_lowercase().as_str() {
                "disk" => {}
                "linuxkernel" => {
                    direct_kernel_boot = true;
                    continue;
                }
                "cd" | "none" | "bios" | "efi" | "linuxinitrd" | "linuxdtb" => continue,
                _ => continue,
            }
        }

        let Some(raw_name) = drive.get("ImageName").and_then(Value::as_str) else {
            continue;
        };
        if raw_name.is_empty() {
            continue;
        }
        // Apple backend drives omit ImageType; optical media is recognised by the .iso extension
        // only, because ReadOnly also applies to ordinary read-only disk images.
        if image_type.is_none() && has_extension_ci(raw_name, "iso") {
            continue;
        }
        validate_filename(raw_name)?;
        let format = DiskFormat::from_filename(raw_name).ok_or_else(|| Error::UnsupportedDiskFormat(raw_name.to_owned()))?;
        if !seen.insert(raw_name.to_lowercase()) {
            return Err(Error::DuplicateDisk);
        }
        if disks.len() >= MAX_DISKS {
            return Err(Error::TooManyDisks { max: MAX_DISKS });
        }
        disks.push(DiskSpec { image_name: raw_name.to_owned(), format, interface, read_only });
    }

    // Decided after the Drive loop because a LinuxKernel drive marks a QEMU machine as direct kernel boot.
    let firmware = match backend {
        Backend::Qemu => {
            let uefi = qemu.and_then(|d| d.get("UEFIBoot")).and_then(as_bool);
            match (architecture, uefi) {
                (Some(Architecture::Aarch64), Some(false)) if direct_kernel_boot => Firmware::Uefi,
                (Some(Architecture::Aarch64), Some(false)) => return Err(Error::UnsupportedFirmware),
                (Some(Architecture::Aarch64), _) => Firmware::Uefi,
                (Some(Architecture::X86), Some(true)) => return Err(Error::UnsupportedFirmware),
                (_, Some(true)) => Firmware::Uefi,
                (_, Some(false)) | (_, None) => Firmware::Bios,
            }
        }
        Backend::Apple => Firmware::Uefi,
    };

    if disks.is_empty() {
        return Err(Error::NoDisks);
    }

    Ok(Machine {
        name,
        backend,
        configuration_version,
        architecture,
        firmware,
        cpus,
        memory_mib,
        guest,
        operating_system,
        direct_kernel_boot: direct_kernel_boot && !apple_efi,
        sound,
        tpm,
        disks,
    })
}

fn as_bool(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(flag) => Some(*flag),
        _ => None,
    }
}

fn parse_architecture(raw: &str) -> Result<Architecture, Error> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "aarch64" | "arm64" => Ok(Architecture::Aarch64),
        "x86_64" | "amd64" => Ok(Architecture::X86_64),
        "i386" | "i486" | "i586" | "i686" | "x86" => Ok(Architecture::X86),
        other => Err(Error::UnsupportedArchitecture(other.to_owned())),
    }
}

fn sanitize_name(raw: &str) -> Result<String, Error> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_NAME_CHARS || trimmed.chars().any(char::is_control) {
        return Err(Error::InvalidName);
    }
    Ok(trimmed.to_owned())
}

fn has_extension_ci(name: &str, ext: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, found)| found.eq_ignore_ascii_case(ext))
}

fn validate_filename(name: &str) -> Result<(), Error> {
    if name.is_empty()
        || name.len() > MAX_FILENAME_BYTES
        || name == "."
        || name == ".."
        || name.starts_with('.')
        || name.ends_with('.')
        || name.trim() != name
        || name.contains('/')
        || name.contains('\\')
        || name.contains(':')
        || name.contains(['<', '>', '"', '|', '?', '*'])
        || name.chars().any(char::is_control)
        || is_windows_reserved_name(name)
    {
        return Err(Error::UnsafeDiskLocation);
    }
    Ok(())
}

fn is_windows_reserved_name(name: &str) -> bool {
    // Windows ignores trailing spaces in the stem, so `NUL .img` opens the NUL device.
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "CONIN$"
            | "CONOUT$"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM0"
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
            | "LPT0"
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

fn infer_guest(operating_system: Option<&str>, icon: Option<&str>, name: &str) -> Option<String> {
    if let Some(os) = operating_system {
        match os.to_ascii_lowercase().as_str() {
            "macos" => return Some("macOS".to_owned()),
            "linux" => return Some("Linux".to_owned()),
            _ => {}
        }
    }
    if let Some(icon) = icon {
        let normalized = icon.trim().to_ascii_lowercase();
        let mapped = match normalized.as_str() {
            "android" => Some("Android"),
            "windows" => Some("Windows"),
            "ubuntu" => Some("Ubuntu"),
            "debian" => Some("Debian"),
            "fedora" => Some("Fedora"),
            "archlinux" | "arch" => Some("Arch Linux"),
            "alpine" => Some("Alpine Linux"),
            "freebsd" => Some("FreeBSD"),
            "openbsd" => Some("OpenBSD"),
            "opensuse" => Some("openSUSE"),
            "linux" => Some("Linux"),
            "macos" | "mac" => Some("macOS"),
            _ => None,
        };
        if let Some(label) = mapped {
            return Some(label.to_owned());
        }
    }
    let lower = name.to_ascii_lowercase();
    if lower.contains("android") || lower.contains("lineage") {
        return Some("Android".to_owned());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const ANDROID_ARM64_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Backend</key>
    <string>QEMU</string>
    <key>ConfigurationVersion</key>
    <integer>4</integer>
    <key>Information</key>
    <dict>
        <key>Icon</key>
        <string>android</string>
        <key>Name</key>
        <string>LineageOS on arm64</string>
    </dict>
    <key>QEMU</key>
    <dict>
        <key>UEFIBoot</key>
        <true/>
        <key>TPMDevice</key>
        <false/>
    </dict>
    <key>Sound</key>
    <array>
        <dict>
            <key>Hardware</key>
            <string>intel-hda</string>
        </dict>
    </array>
    <key>System</key>
    <dict>
        <key>Architecture</key>
        <string>aarch64</string>
        <key>CPUCount</key>
        <integer>4</integer>
        <key>MemorySize</key>
        <integer>4096</integer>
    </dict>
    <key>Drive</key>
    <array>
        <dict>
            <key>ImageType</key>
            <string>CD</string>
            <key>Interface</key>
            <string>USB</string>
        </dict>
        <dict>
            <key>ImageName</key>
            <string>vda.qcow2</string>
            <key>ImageType</key>
            <string>Disk</string>
            <key>Interface</key>
            <string>VirtIO</string>
            <key>ReadOnly</key>
            <false/>
        </dict>
        <dict>
            <key>ImageName</key>
            <string>vdb.qcow2</string>
            <key>ImageType</key>
            <string>Disk</string>
            <key>Interface</key>
            <string>VirtIO</string>
        </dict>
    </array>
</dict>
</plist>
"#;

    #[test]
    fn parses_qemu_multi_disk_utm_config() {
        let vm = read_config(Cursor::new(ANDROID_ARM64_PLIST)).expect("valid UTM plist");
        assert_eq!(vm.name, "LineageOS on arm64");
        assert_eq!(vm.backend, Backend::Qemu);
        assert_eq!(vm.configuration_version, Some(4));
        assert_eq!(vm.architecture, Some(Architecture::Aarch64));
        assert_eq!(vm.firmware, Firmware::Uefi);
        assert_eq!(vm.cpus, Some(4));
        assert_eq!(vm.memory_mib, 4096);
        assert_eq!(vm.guest.as_deref(), Some("Android"));
        assert!(vm.sound);
        assert!(!vm.tpm);
        assert!(!vm.direct_kernel_boot);
        assert_eq!(vm.disks.len(), 2);
        assert_eq!(vm.disks[0].image_name, "vda.qcow2");
        assert_eq!(vm.disks[0].format, DiskFormat::Qcow2);
        assert_eq!(vm.disks[0].interface.as_deref(), Some("VirtIO"));
        assert_eq!(vm.disks[1].image_name, "vdb.qcow2");
    }

    #[test]
    fn handles_apple_backend_and_skips_readonly_isos() {
        let apple_plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
    <key>Backend</key>
    <string>Apple</string>
    <key>ConfigurationVersion</key>
    <integer>4</integer>
    <key>Information</key>
    <dict>
        <key>Name</key>
        <string>Debian Arm</string>
    </dict>
    <key>System</key>
    <dict>
        <key>Boot</key>
        <dict>
            <key>OperatingSystem</key>
            <string>Linux</string>
            <key>UEFIBoot</key>
            <true/>
            <key>EfiVariableStoragePath</key>
            <string>efi_vars.fd</string>
            <key>LinuxKernelPath</key>
            <string>vmlinuz</string>
        </dict>
        <key>CPUCount</key>
        <integer>0</integer>
        <key>MemorySize</key>
        <integer>2048</integer>
    </dict>
    <key>Virtualization</key>
    <dict>
        <key>Audio</key>
        <true/>
    </dict>
    <key>Drive</key>
    <array>
        <dict>
            <key>ImageName</key>
            <string>installer.iso</string>
            <key>ReadOnly</key>
            <true/>
        </dict>
        <dict>
            <key>ImageName</key>
            <string>root.img</string>
            <key>ReadOnly</key>
            <false/>
        </dict>
    </array>
</dict>
</plist>
"#;
        let vm = parse_config(apple_plist.as_bytes()).expect("valid Apple UTM plist");
        assert_eq!(vm.backend, Backend::Apple);
        assert_eq!(vm.architecture, Some(Architecture::Aarch64));
        assert_eq!(vm.firmware, Firmware::Uefi);
        assert_eq!(vm.cpus, None);
        assert_eq!(vm.operating_system.as_deref(), Some("Linux"));
        assert_eq!(vm.guest.as_deref(), Some("Linux"));
        assert!(vm.sound);
        assert!(!vm.direct_kernel_boot);
        assert_eq!(vm.disks.len(), 1);
        assert_eq!(vm.disks[0].image_name, "root.img");
        assert_eq!(vm.disks[0].format, DiskFormat::Raw);
        assert!(!vm.disks[0].read_only);

        let kernel_only = apple_plist.replace("<key>EfiVariableStoragePath</key>\n            <string>efi_vars.fd</string>", "");
        assert!(parse_config(kernel_only.as_bytes()).expect("Apple kernel boot without an EFI store").direct_kernel_boot);

        // A read-only disk image is still a disk; only .iso media is skipped.
        let read_only_root = apple_plist.replace(
            "<string>root.img</string>\n            <key>ReadOnly</key>\n            <false/>",
            "<string>root.img</string>\n            <key>ReadOnly</key>\n            <true/>",
        );
        let vm = parse_config(read_only_root.as_bytes()).expect("read-only Apple disk");
        assert_eq!(vm.disks.len(), 1);
        assert_eq!(vm.disks[0].image_name, "root.img");
        assert!(vm.disks[0].read_only);
    }

    #[test]
    fn rejects_traversal_duplicates_bad_formats_and_oversized_inputs() {
        for bad in [
            "../escape.qcow2",
            "sub/disk.qcow2",
            r"sub\disk.qcow2",
            ".hidden.qcow2",
            "CON.qcow2",
            "NUL .img",
            "COM0.qcow2",
            "LPT0.img",
            "CONIN$.img",
            "CONOUT$.raw",
            "http://a/b.qcow2",
            " vda.qcow2",
            "vda.qcow2 ",
            "disk?.qcow2",
            "disk*.qcow2",
            "disk|copy.qcow2",
        ] {
            let xml = ANDROID_ARM64_PLIST.replace("vda.qcow2", bad);
            assert!(matches!(parse_config(xml.as_bytes()), Err(Error::UnsafeDiskLocation)), "bad={bad}");
        }

        let dup = ANDROID_ARM64_PLIST.replace("vdb.qcow2", "VDA.QCOW2");
        assert!(matches!(parse_config(dup.as_bytes()), Err(Error::DuplicateDisk)));

        let unicode_dup = ANDROID_ARM64_PLIST.replace("vda.qcow2", "\u{00C4}.qcow2").replace("vdb.qcow2", "\u{00E4}.qcow2");
        assert!(matches!(parse_config(unicode_dup.as_bytes()), Err(Error::DuplicateDisk)));

        let int_arch = ANDROID_ARM64_PLIST.replace("<string>aarch64</string>", "<integer>1</integer>");
        assert!(matches!(parse_config(int_arch.as_bytes()), Err(Error::InvalidHardware(_))));

        let bad_ext = ANDROID_ARM64_PLIST.replace("vda.qcow2", "vda.vhdx");
        assert!(matches!(parse_config(bad_ext.as_bytes()), Err(Error::UnsupportedDiskFormat(_))));

        let bad_arch = ANDROID_ARM64_PLIST.replace("aarch64", "ppc64");
        assert!(matches!(parse_config(bad_arch.as_bytes()), Err(Error::UnsupportedArchitecture(_))));

        let arm_bios = ANDROID_ARM64_PLIST.replace("<true/>", "<false/>");
        assert!(matches!(parse_config(arm_bios.as_bytes()), Err(Error::UnsupportedFirmware)));

        let future = ANDROID_ARM64_PLIST.replace("<integer>4</integer>", "<integer>99</integer>");
        assert!(matches!(parse_config(future.as_bytes()), Err(Error::UnsupportedConfigurationVersion(99))));

        let too_big = vec![b' '; MAX_PLIST_BYTES + 1];
        assert!(matches!(read_config(Cursor::new(too_big)), Err(Error::TooLarge { .. })));

        let too_many = r#"<plist version="1.0"><dict>
            <key>Backend</key><string>QEMU</string>
            <key>Drive</key><array>
                <dict><key>ImageType</key><string>Disk</string><key>ImageName</key><string>a.qcow2</string></dict>
                <dict><key>ImageType</key><string>Disk</string><key>ImageName</key><string>b.qcow2</string></dict>
                <dict><key>ImageType</key><string>Disk</string><key>ImageName</key><string>c.qcow2</string></dict>
                <dict><key>ImageType</key><string>Disk</string><key>ImageName</key><string>d.qcow2</string></dict>
                <dict><key>ImageType</key><string>Disk</string><key>ImageName</key><string>e.qcow2</string></dict>
            </array>
        </dict></plist>"#;
        assert!(matches!(parse_config(too_many.as_bytes()), Err(Error::TooManyDisks { max: 4 })));

        let no_disks = r#"<plist version="1.0"><dict>
            <key>Backend</key><string>QEMU</string>
            <key>Drive</key><array>
                <dict><key>ImageType</key><string>CD</string><key>ImageName</key><string>install.iso</string></dict>
            </array>
        </dict></plist>"#;
        assert!(matches!(parse_config(no_disks.as_bytes()), Err(Error::NoDisks)));

        let x86_uefi = r#"<plist version="1.0"><dict>
            <key>Backend</key><string>QEMU</string>
            <key>System</key><dict><key>Architecture</key><string>i386</string></dict>
            <key>QEMU</key><dict><key>UEFIBoot</key><true/></dict>
            <key>Drive</key><array><dict><key>ImageType</key><string>Disk</string><key>ImageName</key><string>dos.img</string></dict></array>
        </dict></plist>"#;
        assert!(matches!(parse_config(x86_uefi.as_bytes()), Err(Error::UnsupportedFirmware)));

        let direct_linux = r#"<plist version="1.0"><dict>
            <key>Backend</key><string>Apple</string>
            <key>System</key><dict><key>Boot</key><dict><key>OperatingSystem</key><string>Linux</string><key>UEFIBoot</key><false/></dict></dict>
            <key>Drive</key><array><dict><key>ImageName</key><string>root.img</string><key>ReadOnly</key><false/></dict></array>
        </dict></plist>"#;
        let direct_linux = parse_config(direct_linux.as_bytes()).expect("direct linux");
        assert!(direct_linux.direct_kernel_boot);
        assert_eq!(direct_linux.firmware, Firmware::Uefi);

        let x86_bios = x86_uefi.replace("<true/>", "<false/>");
        let parsed_x86 = parse_config(x86_bios.as_bytes()).expect("valid x86 bios");
        assert_eq!((parsed_x86.architecture, parsed_x86.firmware), (Some(Architecture::X86), Firmware::Bios));
        assert_eq!(parsed_x86.memory_mib, DEFAULT_MEMORY_MIB);
    }

    #[test]
    fn handles_qemu_direct_kernel_boot_malformed_drive_and_name_guess() {
        let arm_kernel_boot = r#"<plist version="1.0"><dict>
            <key>Backend</key><string>QEMU</string>
            <key>System</key><dict><key>Architecture</key><string>aarch64</string></dict>
            <key>QEMU</key><dict><key>UEFIBoot</key><false/></dict>
            <key>Drive</key><array>
                <dict><key>ImageType</key><string>LinuxKernel</string><key>ImageName</key><string>vmlinuz</string></dict>
                <dict><key>ImageType</key><string>LinuxInitrd</string><key>ImageName</key><string>initrd</string></dict>
                <dict><key>ImageType</key><string>LinuxDTB</string><key>ImageName</key><string>board.dtb</string></dict>
                <dict><key>ImageType</key><string>Disk</string><key>ImageName</key><string>root.qcow2</string></dict>
            </array>
        </dict></plist>"#;
        let parsed_arm = parse_config(arm_kernel_boot.as_bytes()).expect("aarch64 QEMU direct kernel boot");
        assert!(parsed_arm.direct_kernel_boot);
        assert_eq!(parsed_arm.firmware, Firmware::Uefi);

        let drive_dict = r#"<plist version="1.0"><dict>
            <key>Backend</key><string>QEMU</string>
            <key>Drive</key><dict><key>ImageName</key><string>a.qcow2</string></dict>
        </dict></plist>"#;
        assert!(matches!(parse_config(drive_dict.as_bytes()), Err(Error::InvalidPlist(_))));

        let blissful =
            ANDROID_ARM64_PLIST.replace("<string>android</string>", "<string>unknown</string>").replace("LineageOS on arm64", "Blissful Debian");
        assert_eq!(parse_config(blissful.as_bytes()).expect("named machine").guest, None);
    }

    #[test]
    fn hostile_inputs_never_panic() {
        for input in [
            b"".as_slice(),
            b"not a plist",
            b"bplist00\x00\x01\x02",
            b"<plist><array/></plist>",
            b"<!DOCTYPE plist [ <!ENTITY x \"boom\"> ]><plist><dict/></plist>",
            b"<plist><dict><key>Backend</key><integer>1</integer></dict></plist>",
        ] {
            assert!(parse_config(input).is_err());
        }
    }
}
