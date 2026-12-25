//! System and renderer details for an explicitly requested report. The caller owns consent and delivery.

use serde::Serialize;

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
