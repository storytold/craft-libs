//! The computer model, and whether the computer is a virtual machine or a container.

use serde::Serialize;

use super::probe::{Os, Probe, short_line};

/// The virtual machine that the system runs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum VirtualMachine {
    /// No sign of one was found.
    NotDetected,
    /// VMware.
    VMware,
    /// VirtualBox.
    VirtualBox,
    /// Parallels.
    Parallels,
    /// Hyper-V.
    HyperV,
    /// The Windows Subsystem for Linux.
    Wsl,
    /// QEMU, with or without KVM.
    Qemu,
    /// Xen.
    Xen,
    /// One of another kind.
    Other,
}

/// The container that the app runs in. A Flatpak or a Snap is a [`PackageKind`](super::PackageKind) and not a container.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum Container {
    /// No sign of one was found.
    NotDetected,
    /// Docker.
    Docker,
    /// Podman, which Toolbx and Distrobox use too.
    Podman,
    /// One of another kind.
    Other,
}

/// What the firmware says about the computer. It holds no serial number and no other id of the one computer.
#[derive(Clone, Debug, Default)]
pub(super) struct Firmware {
    pub(super) vendor: Option<String>,
    pub(super) name: Option<String>,
    /// The name that is sold, where `name` is a number (Lenovo).
    pub(super) version: Option<String>,
}

impl Firmware {
    /// The firmware's texts, or `hw.model` on macOS.
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    pub(super) fn here() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self { name: craft_appkit::sysctl::text(c"hw.model"), ..Self::default() }
        }
        #[cfg(not(target_os = "macos"))]
        {
            use sysinfo::Product;
            Self { vendor: Product::vendor_name(), name: Product::name(), version: Product::version() }
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    pub(super) fn here() -> Self {
        Self::default()
    }

    /// The model for a report, without the texts that a maker forgot to fill in.
    pub(super) fn model(&self) -> Option<String> {
        let filled = |text: &Option<String>| text.as_deref().and_then(short_line).filter(|text| !is_placeholder(text));
        let (vendor, name) = (filled(&self.vendor), filled(&self.name)?);
        let version = filled(&self.version).filter(|_| vendor.as_deref().is_some_and(|vendor| vendor.eq_ignore_ascii_case("lenovo")));
        let vendor = vendor.filter(|vendor| !name.to_lowercase().starts_with(&vendor.to_lowercase()));
        short_line(&[vendor, version, Some(name)].into_iter().flatten().collect::<Vec<_>>().join(" "))
    }
}

fn is_placeholder(text: &str) -> bool {
    const PLACEHOLDERS: [&str; 10] = [
        "to be filled by o.e.m.",
        "system manufacturer",
        "system product name",
        "system version",
        "default string",
        "not applicable",
        "not specified",
        "invalid",
        "none",
        "o.e.m.",
    ];
    PLACEHOLDERS.contains(&text.to_lowercase().as_str())
}

/// The virtual machine; `None` when nothing that would tell it can be read. `hypervisor` is the system's own flag for a
/// virtual machine, where it has one.
pub(super) fn virtual_machine(os: Os, firmware: &Firmware, hypervisor: Option<bool>, probe: &dyn Probe) -> Option<VirtualMachine> {
    if os == Os::Linux && probe.read("/proc/sys/kernel/osrelease").is_some_and(|release| release.to_lowercase().contains("microsoft")) {
        return Some(VirtualMachine::Wsl);
    }
    let texts: Vec<String> = [&firmware.vendor, &firmware.name].into_iter().flatten().map(|text| text.to_lowercase()).collect();
    let text = texts.join(" ");
    let has = |names: &[&str]| names.iter().any(|name| text.contains(name));
    let named = if has(&["parallels"]) {
        Some(VirtualMachine::Parallels)
    } else if has(&["vmware"]) {
        Some(VirtualMachine::VMware)
    } else if has(&["virtualbox", "innotek"]) {
        Some(VirtualMachine::VirtualBox)
    } else if has(&["microsoft corporation virtual machine"]) {
        Some(VirtualMachine::HyperV)
    } else if has(&["qemu", "kvm", "bochs"]) {
        Some(VirtualMachine::Qemu)
    } else if has(&["xen"]) {
        Some(VirtualMachine::Xen)
    } else if has(&["virtualmac", "apple virtualization"]) {
        Some(VirtualMachine::Other)
    } else {
        None
    };
    // Linux lists `hypervisor` among the processor flags of a guest on x86.
    let flagged = hypervisor.or_else(|| {
        let cpuinfo = (os == Os::Linux).then(|| probe.read("/proc/cpuinfo")).flatten()?;
        let flags = cpuinfo.lines().find(|line| line.starts_with("flags"))?;
        Some(flags.split_whitespace().any(|flag| flag == "hypervisor"))
    });
    named.or(match flagged {
        Some(true) => Some(VirtualMachine::Other),
        Some(false) => Some(VirtualMachine::NotDetected),
        None => (!texts.is_empty()).then_some(VirtualMachine::NotDetected),
    })
}

/// The container, from the files that container programs leave in it. Linux only.
pub(super) fn container(os: Os, probe: &dyn Probe) -> Option<Container> {
    if os != Os::Linux {
        return None;
    }
    let manager = probe.read("/run/systemd/container").or_else(|| probe.var("container"));
    Some(if probe.exists("/run/.containerenv") {
        Container::Podman
    } else if probe.exists("/.dockerenv") {
        Container::Docker
    } else {
        match manager.as_deref().map(str::trim) {
            None | Some("" | "flatpak" | "wsl") => Container::NotDetected,
            Some("docker") => Container::Docker,
            Some("podman") => Container::Podman,
            Some(_) => Container::Other,
        }
    })
}

/// The system's own flag for a virtual machine: `kern.hv_vmm_present` on macOS.
pub(super) fn hypervisor_flag() -> Option<bool> {
    #[cfg(target_os = "macos")]
    {
        craft_appkit::sysctl::number(c"kern.hv_vmm_present").and_then(binary_flag)
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// The build number of macOS, such as `25A354`.
pub(super) fn os_build() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        craft_appkit::sysctl::text(c"kern.osversion").as_deref().and_then(short_line)
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// Whether the system translates this build for another processor: an Intel build on Apple silicon, or an x86 build on
/// Windows for Arm.
pub(super) fn translated() -> Option<bool> {
    #[cfg(target_os = "macos")]
    {
        translated_flag(craft_appkit::sysctl::number(c"sysctl.proc_translated"))
    }
    #[cfg(windows)]
    {
        craft_win32::system::is_arm64().map(|arm64| arm64 && !cfg!(target_arch = "aarch64"))
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        None
    }
}

/// Decodes the macOS translation flag. Intel Macs have no flag.
#[cfg(any(target_os = "macos", test))]
pub(super) fn translated_flag(value: Option<i32>) -> Option<bool> {
    binary_flag(value.unwrap_or(0))
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn binary_flag(value: i32) -> Option<bool> {
    match value {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}
