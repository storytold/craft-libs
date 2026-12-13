//! Windows apps with a start-up ladder test each driver in its own child.
//! Leave the single-shot backend policy in device::windows to apps without a ladder.

use std::sync::Arc;

use egui_wgpu::wgpu::{AdapterInfo, Backends, DeviceType, PowerPreference};

use super::{Mode, software_rasterizer};

pub(super) fn configure(setup: &mut egui_wgpu::WgpuSetupCreateNew, mode: Mode, backend_override: Option<Backends>) {
    if mode == Mode::Default {
        crate::device::configure_indirect_validation(setup);
    }
    crate::device::configure_dx12_compiler(setup);
    if let Some(backends) = backend_override {
        // A deliberate DX12 choice permits WARP. Let wgpu choose as usual.
        setup.instance_descriptor.backends = backends;
        return;
    }
    // Even creating a GL instance can crash
    // in atio6axx.dll, so only the dedicated GL attempt may load it.
    setup.instance_descriptor.backends = match mode {
        Mode::Default => Backends::DX12 | Backends::VULKAN,
        Mode::OpenGl => Backends::GL,
        _ => Backends::DX12,
    };
    let descriptor = Arc::clone(&setup.device_descriptor);
    let preference = setup.power_preference;
    setup.native_adapter_selector = Some(Arc::new(move |adapters, surface| {
        adapters
            .iter()
            .filter(|a| hardware(&a.get_info()) && surface.is_none_or(|s| a.is_surface_supported(s)))
            .filter(|a| descriptor(a).required_limits.check_limits(&a.limits()))
            .min_by_key(|a| {
                let info = a.get_info();
                let preferred = match preference {
                    PowerPreference::LowPower => DeviceType::IntegratedGpu,
                    _ => DeviceType::DiscreteGpu,
                };
                // Retain the suite's DX12 preference when both APIs work.
                (info.backend != egui_wgpu::wgpu::Backend::Dx12, info.device_type != preferred)
            })
            .cloned()
            .ok_or_else(|| "no compatible hardware graphics adapter".to_string())
    }));
}

fn hardware(info: &AdapterInfo) -> bool {
    let name = info.name.to_ascii_lowercase();
    if software_rasterizer(info).is_some()
        || ["basic render", "basic display", "gdi generic", "software", "swrast", "warp"].iter().any(|s| name.contains(s))
    {
        return false;
    }
    match info.device_type {
        DeviceType::DiscreteGpu | DeviceType::IntegratedGpu => true,
        // GL reports many GPUs as Other. The renderer can omit the vendor
        // (e.g. Quadro), so also use the AMD, NVIDIA and Intel PCI IDs.
        DeviceType::Other => {
            matches!(info.vendor, 0x1002 | 0x10de | 0x8086)
                || ["intel", "nvidia", "geforce", "radeon", "amd ", "adreno"].iter().any(|s| name.contains(s))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_wgpu::{WgpuSetupCreateNew, wgpu::Backend};

    #[test]
    fn gl_needs_positive_hardware_evidence_even_when_the_driver_reports_other() {
        let mut info = AdapterInfo::new(DeviceType::Other, Backend::Gl);
        for name in ["", "unknown", "GDI Generic", "Microsoft Basic Render Driver", "ANGLE (Intel, WARP)", "NVIDIA SwiftShader"] {
            info.name = name.to_string();
            assert!(!hardware(&info), "{name}");
        }
        for name in ["Intel(R) HD Graphics 4600", "NVIDIA GeForce 8600 GT", "AMD Radeon HD 7470"] {
            info.name = name.to_string();
            assert!(hardware(&info), "{name}");
        }
        info.name = "Quadro P2000/PCIe/SSE2".into();
        info.vendor = 0x10de;
        assert!(hardware(&info));
        info.name = "llvmpipe".into();
        assert!(!hardware(&info), "a hardware vendor ID must not override a software renderer");
        info.name = "NVIDIA GeForce 8600 GT".into();
        info.device_type = DeviceType::Cpu;
        assert!(!hardware(&info));
        info.device_type = DeviceType::IntegratedGpu;
        for name in ["llvmpipe", "softpipe", "Mesa software rasterizer"] {
            info.name = name.to_string();
            assert!(!hardware(&info), "{name}");
        }
    }

    #[test]
    fn automatic_probes_isolate_gl_and_reject_warp_but_explicit_dx12_allows_it() {
        for mode in [Mode::Default, Mode::Dx12, Mode::OpenGl] {
            let mut setup = WgpuSetupCreateNew::without_display_handle();
            configure(&mut setup, mode, None);
            let expected = match mode {
                Mode::Default => Backends::VULKAN | Backends::DX12,
                Mode::Dx12 => Backends::DX12,
                _ => Backends::GL,
            };
            assert_eq!(setup.instance_descriptor.backends, expected);
            assert!(setup.native_adapter_selector.is_some());
        }
        let mut warp = AdapterInfo::new(DeviceType::Cpu, Backend::Dx12);
        warp.name = "Microsoft Basic Render Driver".into();
        assert!(!hardware(&warp));
        let mut setup = WgpuSetupCreateNew::without_display_handle();
        configure(&mut setup, Mode::Default, Some(Backends::DX12));
        assert_eq!(setup.instance_descriptor.backends, Backends::DX12);
        assert!(setup.native_adapter_selector.is_none());
    }
}
