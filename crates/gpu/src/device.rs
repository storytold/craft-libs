//! The GPU start-up choices, one module per platform.
//!
//! The Windows and Linux choices are compiled under tests on every platform too, so their trials run on every CI
//! host; the parts that talk to the system stay gated to their platform. The macOS module is only wiring.

#[cfg(any(target_os = "linux", test))]
pub(crate) mod drm;
#[cfg(any(target_os = "linux", test))]
pub(crate) mod linux;
#[cfg(target_os = "macos")]
pub(crate) mod macos;
#[cfg(any(windows, test))]
pub(crate) mod windows;

/// Sets the GPU start-up choices of the running platform on `setup`: the backends, the power preference, the DX12
/// shader compiler and, on Linux, the DRM device to render on. Call it before eframe creates the wgpu instance.
pub fn configure(setup: &mut egui_wgpu::WgpuSetupCreateNew) {
    #[cfg(windows)]
    windows::configure(setup);
    configure_indirect_validation(setup);
    // egui-wgpu draws on the discrete GPU by default; draw on the GPU that drives the screen instead.
    #[cfg(target_os = "linux")]
    {
        setup.native_adapter_selector = Some(std::sync::Arc::new(linux::pick_adapter));
    }
    // Other platforms keep egui-wgpu's own choices.
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    let _ = setup;
}

/// Sets the DirectX 12 shader compiler the default mode uses on Windows; other platforms have no DirectX 12.
pub(crate) fn configure_dx12_compiler(setup: &mut egui_wgpu::WgpuSetupCreateNew) {
    #[cfg(any(windows, test))]
    windows::configure_compiler(setup);
    #[cfg(not(any(windows, test)))]
    let _ = setup;
}

/// Asks wgpu for small GPU memory blocks on `setup`'s device, which can lower idle memory. Some backends
/// ignore this hint. Opt-in: call it after `configure`, which may replace the descriptor, and only for apps that want it.
pub fn small_memory_blocks(setup: &mut egui_wgpu::WgpuSetupCreateNew) {
    let describe = std::sync::Arc::clone(&setup.device_descriptor);
    setup.device_descriptor = std::sync::Arc::new(move |adapter| with_small_memory_blocks(describe(adapter)));
}

/// `descriptor` with small memory blocks; its other fields stay.
pub(crate) fn with_small_memory_blocks(descriptor: egui_wgpu::wgpu::DeviceDescriptor<'static>) -> egui_wgpu::wgpu::DeviceDescriptor<'static> {
    egui_wgpu::wgpu::DeviceDescriptor { memory_hints: egui_wgpu::wgpu::MemoryHints::MemoryUsage, ..descriptor }
}

/// Applies the platform's indirect-call validation policy.
pub(crate) fn configure_indirect_validation(setup: &mut egui_wgpu::WgpuSetupCreateNew) {
    #[cfg(target_os = "macos")]
    macos::configure(setup);
    #[cfg(not(target_os = "macos"))]
    let _ = setup;
}
