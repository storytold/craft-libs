//! System and renderer details for an explicitly requested report. The caller owns consent and delivery.
//!
//! [`collect`] takes a snapshot of the OS, processor and memory. [`FactReader`] reads more facts, each within a time limit:
//! the displays, the package kind, the computer model, the desktop, and the kind of folder that a file is in.
//! The reader does not collect serial numbers, user names, computer names, network addresses or paths as facts.
//! The computer model is text the maker put in the firmware.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;

mod computer;
mod desktop;
mod displays;
mod fact;
mod folder;
mod package;
mod probe;
#[cfg(test)]
mod tests;

pub use computer::{Container, VirtualMachine};
pub use desktop::{DesktopFacts, PortalVersions, SessionKind};
pub use displays::DisplayFacts;
pub use fact::Fact;
pub use folder::{FolderFacts, Place};
pub use package::PackageKind;

use computer::Firmware;
use fact::Slot;
use probe::{Here, Os, Probe as _};

/// The time that a fact gets unless [`FactReader::with_limit`] sets another one.
pub const TIME_LIMIT: Duration = Duration::from_secs(2);

/// What the app itself knows about the facts.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct AppFacts {
    /// The displays from the app's window library. They fill gaps in the system's list.
    /// They stand in when the system has no list (as on Wayland) or takes too long to answer.
    pub displays: Vec<DisplayFacts>,
    /// The kind of package, when the app has a mark of its own for it. The reader then does not look for it.
    pub package: Option<PackageKind>,
}

/// The facts about the system, each with its own answer. A fact that the system does not tell is left out when
/// serialized; one without an answer in time says so.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SystemFacts {
    /// The OS, processor and memory of [`collect`], without renderer details.
    #[serde(skip_serializing_if = "Fact::is_unknown")]
    pub system: Fact<SystemDiagnostics>,
    /// The build number of macOS, such as `25A354`. The other systems have theirs in
    /// [`SystemDiagnostics::kernel_version`].
    #[serde(skip_serializing_if = "Fact::is_unknown")]
    pub macos_build: Fact<String>,
    /// Whether the system translates this build for another processor (macOS and Windows).
    #[serde(skip_serializing_if = "Fact::is_unknown")]
    pub translated: Fact<bool>,
    /// The kind of package that this copy of the app came in.
    #[serde(skip_serializing_if = "Fact::is_unknown")]
    pub package: Fact<PackageKind>,
    /// Flatpak permissions and folder exclusions, with private paths hidden.
    #[serde(skip_serializing_if = "Fact::is_unknown")]
    pub sandbox_permissions: Fact<Vec<String>>,
    /// The printing programs missing from the absolute folders in `PATH` (Linux).
    #[serde(skip_serializing_if = "Fact::is_unknown")]
    pub missing_programs: Fact<Vec<&'static str>>,
    /// The maker and model of the computer, or the model identifier of a Mac.
    #[serde(skip_serializing_if = "Fact::is_unknown")]
    pub computer_model: Fact<String>,
    /// The virtual machine that the system runs in.
    #[serde(skip_serializing_if = "Fact::is_unknown")]
    pub virtual_machine: Fact<VirtualMachine>,
    /// The container that the app runs in (Linux).
    #[serde(skip_serializing_if = "Fact::is_unknown")]
    pub container: Fact<Container>,
    /// The displays. Uses the app's list when the system has no list or takes too long to answer.
    #[serde(skip_serializing_if = "Fact::is_unknown")]
    pub displays: Fact<Vec<DisplayFacts>>,
    /// The desktop (Linux).
    #[serde(skip_serializing_if = "Fact::is_unknown")]
    pub desktop: Fact<DesktopFacts>,
    /// The versions of the desktop portal's interfaces (Linux).
    #[serde(skip_serializing_if = "Fact::is_unknown")]
    pub portal: Fact<PortalVersions>,
}

/// One place for each kind of question.
#[derive(Debug, Default)]
struct Slots {
    system: Slot,
    macos_build: Slot,
    translated: Slot,
    computer_model: Slot,
    virtual_machine: Slot,
    container: Slot,
    package: Slot,
    sandbox: Slot,
    programs: Slot,
    displays: Slot,
    /// The request to the main thread for AppKit's part of the displays.
    main_thread: Slot,
    desktop: Slot,
    portal: Slot,
    folder: Slot,
}

/// Reads facts on threads of its own and waits for each one no longer than the time limit.
///
/// Keep one reader for as long as the app runs, or clones of it. A question that never gets its answer keeps its thread,
/// and the reader then answers further questions of that kind with [`Fact::NotChecked`] instead of starting another thread.
///
/// Call it on a worker. On macOS the usable areas of the displays come from the main thread, so they are missing when that
/// thread waits for the reader.
#[derive(Clone, Debug)]
pub struct FactReader {
    limit: Duration,
    slots: Arc<Slots>,
}

impl Default for FactReader {
    fn default() -> Self {
        Self { limit: TIME_LIMIT, slots: Arc::default() }
    }
}

impl FactReader {
    /// A reader with [`TIME_LIMIT`].
    pub fn new() -> Self {
        Self::default()
    }

    /// The same reader with another time limit, which is one hour at most.
    #[must_use]
    pub fn with_limit(self, limit: Duration) -> Self {
        Self { limit: limit.min(Duration::from_secs(3600)), ..self }
    }

    /// Reads every fact at the same time, so the call takes no longer than the limit of one fact.
    pub fn system(&self, app: &AppFacts) -> SystemFacts {
        let Some(os) = Os::here() else {
            return SystemFacts { package: app.package.into(), displays: displays::merged(None, &app.displays).into(), ..SystemFacts::default() };
        };
        // AppKit's part of the displays gets half of the time, and never more than half of the usual limit: a program
        // without a running main loop does not answer at all.
        let main_thread_limit = self.limit.min(TIME_LIMIT) / 2;
        let deadline = Instant::now() + self.limit;
        let slots = &self.slots;

        let system = slots.system.ask(|| collect(RuntimeDiagnostics::default()));
        let macos_build = slots.macos_build.ask(computer::os_build);
        let translated = slots.translated.ask(computer::translated);
        let computer_model = slots.computer_model.ask(|| Firmware::here().model());
        let virtual_machine = slots.virtual_machine.ask(move || computer::virtual_machine(os, &Firmware::here(), computer::hypervisor_flag(), &Here));
        let container = slots.container.ask(move || computer::container(os, &Here));
        let package = app.package.is_none().then(|| slots.package.ask(move || package::kind(os, &Here)));
        let sandbox = slots
            .sandbox
            .ask(move || (os == Os::Linux).then(|| Here.read("/.flatpak-info")).flatten().map(|info| package::flatpak_permissions(&info)));
        let programs = slots.programs.ask(move || (os == Os::Linux).then(|| package::missing_programs(&Here)));
        let main_thread = slots.main_thread.clone();
        let displays = slots.displays.ask(move || displays::read(main_thread_limit, &main_thread));
        let desktop = slots.desktop.ask(move || desktop::desktop(os, &Here, desktop::gnome_shell_version));
        let portal = slots.portal.ask(desktop::portal);

        SystemFacts {
            system: system.wait(deadline),
            macos_build: macos_build.wait(deadline),
            translated: translated.wait(deadline),
            package: package.map_or_else(|| app.package.into(), |package| package.wait(deadline)),
            sandbox_permissions: sandbox.wait(deadline),
            missing_programs: programs.wait(deadline),
            computer_model: computer_model.wait(deadline),
            virtual_machine: virtual_machine.wait(deadline),
            container: container.wait(deadline),
            displays: with_app_displays(displays.wait(deadline), &app.displays),
            desktop: desktop.wait(deadline),
            portal: portal.wait(deadline),
        }
    }

    /// The kind of place that `path` is in; for a path that does not exist, that of the nearest folder above it that does.
    /// A share that is gone can keep the system waiting: the answer is then [`Fact::NotAnswered`], and
    /// [`Fact::NotChecked`] for each call until that question ends.
    pub fn folder(&self, path: &Path) -> Fact<FolderFacts> {
        if !available() {
            return Fact::Unknown;
        }
        let path = path.to_path_buf();
        self.folder_with(move || folder::read(&path))
    }

    fn folder_with(&self, read: impl FnOnce() -> Option<FolderFacts> + Send + 'static) -> Fact<FolderFacts> {
        let deadline = Instant::now() + self.limit;
        self.slots.folder.ask(read).wait(deadline)
    }
}

/// The system's displays with what the app knows, or the app's own list when the system gave none.
fn with_app_displays(system: Fact<Vec<DisplayFacts>>, app: &[DisplayFacts]) -> Fact<Vec<DisplayFacts>> {
    match system {
        Fact::Known(system) => displays::merged(Some(system), app).into(),
        none => displays::merged(None, app).map_or(none, Fact::Known),
    }
}

/// Values already available to the app's renderer when the user sends a report.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RuntimeDiagnostics {
    /// Model name of the active graphics adapter.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graphics_adapter: Option<String>,
    /// Rendering API in use, such as Metal, Vulkan, or Direct3D 12.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graphics_backend: Option<String>,
    /// CPU time spent on the previous frame, in whole milliseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_frame_cpu_ms: Option<u64>,
}

/// The allowlisted fields of a diagnostics attachment. Missing readings are left out when serialized.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SystemDiagnostics {
    /// The operating system name.
    pub os: String,
    /// The operating system release.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os_version: Option<String>,
    /// The running kernel version (the OS build number on Windows).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kernel_version: Option<String>,
    /// The architecture of this app build.
    pub architecture: &'static str,
    /// CPU model name as reported by the OS.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_model: Option<String>,
    /// Number of logical processors reported by the OS.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logical_cpus: Option<usize>,
    /// Total system RAM rounded to the nearest GiB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_gib: Option<u64>,
    /// Optional graphics and frame information from the running app.
    #[serde(flatten)]
    pub runtime: RuntimeDiagnostics,
}

/// Whether this build can read native system diagnostics.
pub const fn available() -> bool {
    cfg!(any(target_os = "linux", target_os = "macos", windows))
}

/// Reads a single system snapshot. Call on a worker after the user opts in. Unsupported targets return `None`.
pub fn collect(runtime: RuntimeDiagnostics) -> Option<SystemDiagnostics> {
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    {
        use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};

        const GIB: u64 = 1 << 30;
        let system = System::new_with_specifics(
            RefreshKind::nothing().with_cpu(CpuRefreshKind::nothing()).with_memory(MemoryRefreshKind::nothing().with_ram()),
        );
        let cpus = system.cpus();
        let memory = system.total_memory();
        Some(SystemDiagnostics {
            os: System::name().unwrap_or_else(|| std::env::consts::OS.to_owned()),
            os_version: System::os_version(),
            kernel_version: System::kernel_version(),
            architecture: std::env::consts::ARCH,
            cpu_model: cpus.iter().map(|cpu| cpu.brand().trim()).find(|brand| !brand.is_empty()).map(str::to_owned),
            logical_cpus: (!cpus.is_empty()).then_some(cpus.len()),
            memory_gib: (memory > 0).then_some((memory.saturating_add(GIB / 2) / GIB).max(1)),
            runtime,
        })
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = runtime;
        None
    }
}
