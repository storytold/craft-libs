//! Compute device selection (`Auto`, `Cpu`, `Cuda`, `Metal`) and capability probing.
//!
//! All workspace crates keep `#![forbid(unsafe_code)]`; optional GPU acceleration delegates
//! strictly to `candle-core`'s own `cuda` / `metal` backends when those Cargo features are
//! enabled, and automatically falls back to the CPU when no compatible GPU is compiled in or
//! available at runtime.

use serde::{Deserialize, Serialize};

/// The compute device requested by a caller or user preference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ComputeDevice {
    /// Prefer CUDA (on NVIDIA) or Metal (on Apple Silicon) when compiled in and available at
    /// runtime; otherwise fall back to CPU automatically.
    #[default]
    Auto,
    /// Force CPU execution even when a GPU is available.
    Cpu,
    /// Request a specific NVIDIA CUDA ordinal (falls back to CPU if unavailable).
    Cuda(usize),
    /// Request a specific Apple Metal ordinal (falls back to CPU if unavailable).
    Metal(usize),
}

impl ComputeDevice {
    /// Stable preference string (`"auto"`, `"cpu"`, `"cuda"`, `"metal"`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Cpu => "cpu",
            Self::Cuda(_) => "cuda",
            Self::Metal(_) => "metal",
        }
    }

    /// Parse a preference string (`"auto"`, `"cpu"`, `"cuda"`, `"cuda:1"`, `"metal"`, `"metal:0"`).
    pub fn parse(s: &str) -> Option<Self> {
        let trimmed = s.trim().to_ascii_lowercase();
        match trimmed.as_str() {
            "auto" => Some(Self::Auto),
            "cpu" => Some(Self::Cpu),
            "cuda" => Some(Self::Cuda(0)),
            "metal" => Some(Self::Metal(0)),
            _ => {
                if let Some(idx) = trimmed.strip_prefix("cuda:") {
                    idx.parse::<usize>().ok().map(Self::Cuda)
                } else if let Some(idx) = trimmed.strip_prefix("metal:") {
                    idx.parse::<usize>().ok().map(Self::Metal)
                } else {
                    None
                }
            }
        }
    }
}

/// The active compute backend actually selected at runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ComputeBackend {
    Cpu,
    Cuda,
    Metal,
}

impl ComputeBackend {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Cuda => "CUDA GPU",
            Self::Metal => "Metal GPU",
        }
    }

    pub fn is_gpu(self) -> bool {
        !matches!(self, Self::Cpu)
    }
}

/// Diagnostic summary of the compute backend for UI status badges and benchmarks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputeStatus {
    pub requested: ComputeDevice,
    pub active: ComputeBackend,
    pub device_label: String,
    pub cuda_compiled: bool,
    pub metal_compiled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<String>,
}

/// Whether this build has any GPU inference backend compiled in.
pub const fn gpu_compiled() -> bool {
    cfg!(any(feature = "cuda", feature = "metal"))
}

/// Whether CUDA support was compiled into this build.
pub const fn cuda_compiled() -> bool {
    cfg!(feature = "cuda")
}

/// Whether Metal support was compiled into this build.
pub const fn metal_compiled() -> bool {
    cfg!(feature = "metal")
}

/// Probe which compute backend will be used for `requested`, without allocating model weights.
pub fn probe(requested: ComputeDevice) -> ComputeStatus {
    #[cfg(feature = "candle")]
    {
        resolve_device(requested).1
    }
    #[cfg(not(feature = "candle"))]
    {
        let fallback_reason = match requested {
            ComputeDevice::Cpu => None,
            ComputeDevice::Auto => None,
            ComputeDevice::Cuda(_) | ComputeDevice::Metal(_) => Some("built without the `candle` inference feature".into()),
        };
        ComputeStatus {
            requested,
            active: ComputeBackend::Cpu,
            device_label: "CPU".into(),
            cuda_compiled: cuda_compiled(),
            metal_compiled: metal_compiled(),
            fallback_reason,
        }
    }
}

/// Resolve a `candle_core::Device` for `requested`, falling back cleanly to `Device::Cpu` on
/// missing features, missing drivers, or invalid GPU ordinals.
#[cfg(feature = "candle")]
pub fn resolve_device(requested: ComputeDevice) -> (candle_core::Device, ComputeStatus) {
    let cpu = |reason: Option<String>| {
        (
            candle_core::Device::Cpu,
            ComputeStatus {
                requested,
                active: ComputeBackend::Cpu,
                device_label: "CPU".into(),
                cuda_compiled: cuda_compiled(),
                metal_compiled: metal_compiled(),
                fallback_reason: reason,
            },
        )
    };

    match requested {
        ComputeDevice::Cpu => cpu(None),
        ComputeDevice::Cuda(ordinal) => try_cuda(requested, ordinal).unwrap_or_else(cpu),
        ComputeDevice::Metal(ordinal) => try_metal(requested, ordinal).unwrap_or_else(cpu),
        ComputeDevice::Auto => {
            if let Ok(found) = try_cuda(requested, 0) {
                return found;
            }
            if let Ok(found) = try_metal(requested, 0) {
                return found;
            }
            cpu(None)
        }
    }
}

#[cfg(feature = "candle")]
fn try_cuda(requested: ComputeDevice, ordinal: usize) -> Result<(candle_core::Device, ComputeStatus), Option<String>> {
    #[cfg(feature = "cuda")]
    {
        match candle_core::Device::new_cuda(ordinal) {
            Ok(device) => Ok((
                device,
                ComputeStatus {
                    requested,
                    active: ComputeBackend::Cuda,
                    device_label: format!("CUDA GPU #{ordinal}"),
                    cuda_compiled: true,
                    metal_compiled: metal_compiled(),
                    fallback_reason: None,
                },
            )),
            Err(error) => Err(Some(format!("CUDA #{ordinal} unavailable: {error}"))),
        }
    }
    #[cfg(not(feature = "cuda"))]
    {
        let _ = (requested, ordinal);
        Err(Some("CUDA backend is not enabled in this build (compile with `--features cuda`)".into()))
    }
}

#[cfg(feature = "candle")]
fn try_metal(requested: ComputeDevice, ordinal: usize) -> Result<(candle_core::Device, ComputeStatus), Option<String>> {
    #[cfg(feature = "metal")]
    {
        match candle_core::Device::new_metal(ordinal) {
            Ok(device) => Ok((
                device,
                ComputeStatus {
                    requested,
                    active: ComputeBackend::Metal,
                    device_label: format!("Metal GPU #{ordinal}"),
                    cuda_compiled: cuda_compiled(),
                    metal_compiled: true,
                    fallback_reason: None,
                },
            )),
            Err(error) => Err(Some(format!("Metal #{ordinal} unavailable: {error}"))),
        }
    }
    #[cfg(not(feature = "metal"))]
    {
        let _ = (requested, ordinal);
        Err(Some("Metal backend is not enabled in this build (compile with `--features metal`)".into()))
    }
}

/// Preferred compute dtype for `device`: `F16` on GPU (halves VRAM and unlocks Tensor Cores),
/// `F32` on CPU (avoids software f16 emulation overhead).
#[cfg(feature = "candle")]
pub fn preferred_dtype(device: &candle_core::Device) -> candle_core::DType {
    if device.is_cpu() { candle_core::DType::F32 } else { candle_core::DType::F16 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_device_round_trips_strings() {
        assert_eq!(ComputeDevice::parse("auto"), Some(ComputeDevice::Auto));
        assert_eq!(ComputeDevice::parse("CPU"), Some(ComputeDevice::Cpu));
        assert_eq!(ComputeDevice::parse("cuda"), Some(ComputeDevice::Cuda(0)));
        assert_eq!(ComputeDevice::parse("cuda:2"), Some(ComputeDevice::Cuda(2)));
        assert_eq!(ComputeDevice::parse("metal:1"), Some(ComputeDevice::Metal(1)));
        assert_eq!(ComputeDevice::parse("vulkan"), None);
        assert_eq!(ComputeDevice::Auto.as_str(), "auto");
        assert_eq!(ComputeDevice::Cpu.as_str(), "cpu");
    }

    #[test]
    fn cpu_probe_never_fails_and_auto_falls_back_gracefully() {
        let cpu = probe(ComputeDevice::Cpu);
        assert_eq!(cpu.active, ComputeBackend::Cpu);
        assert!(cpu.fallback_reason.is_none());

        let auto = probe(ComputeDevice::Auto);
        if !gpu_compiled() {
            assert_eq!(auto.active, ComputeBackend::Cpu);
        }

        let explicit_cuda = probe(ComputeDevice::Cuda(99));
        if !cuda_compiled() {
            assert_eq!(explicit_cuda.active, ComputeBackend::Cpu);
            assert!(explicit_cuda.fallback_reason.is_some());
        }
    }
}
