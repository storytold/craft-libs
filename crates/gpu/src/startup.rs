//! The graphics start-up ladder of an app on eframe's wgpu backend: the modes it can start in, the saved state that
//! steps down a mode after dead starts, and the settings each mode applies to the wgpu setup.

use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;

use egui_wgpu::wgpu;

pub mod probe;

/// One graphics start-up configuration.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// The platform's usual choice ([`crate::configure`]).
    Default,
    /// DirectX 12 only.
    Dx12,
    /// The low-power GPU.
    LowPower,
    /// A software rasterizer.
    Software,
}

impl Mode {
    /// The mode's name: `default`, `dx12`, `low-power` or `software`.
    pub fn name(self) -> &'static str {
        let _ = self;
        todo!("pf.C1a")
    }

    /// The mode called `name`; `None` for a name that is no mode or is not on this platform's [`LADDER`].
    pub fn parse(name: &str) -> Option<Mode> {
        let _ = name;
        todo!("pf.C1a")
    }
}

/// The modes this platform steps through, from the first choice down.
#[cfg(windows)]
pub const LADDER: &[Mode] = &[Mode::Default, Mode::Dx12, Mode::Software];
/// The modes this platform steps through, from the first choice down.
#[cfg(target_os = "macos")]
pub const LADDER: &[Mode] = &[Mode::Default];
/// The modes this platform steps through, from the first choice down.
#[cfg(not(any(windows, target_os = "macos")))]
pub const LADDER: &[Mode] = &[Mode::Default, Mode::LowPower, Mode::Software];

/// Applies `mode` to `setup`: `Default` is [`crate::configure`]; the fallback modes restrict to their safe backends and
/// run the same indirect-validation rule.
pub fn apply(setup: &mut egui_wgpu::WgpuSetupCreateNew, mode: Mode) {
    let _ = (setup, mode);
    todo!("pf.C1c")
}

/// The first of `adapters` that [`software_rasterizer`] accepts and that can draw to `surface`.
pub fn software_adapter(adapters: &[wgpu::Adapter], surface: Option<&wgpu::Surface<'_>>) -> Result<wgpu::Adapter, String> {
    let _ = (adapters, surface);
    todo!("pf.C1d")
}

/// The description `software rasterizer (<name>, <type>)` when `info` is a CPU adapter (`DeviceType::Cpu`, or a name
/// containing `llvmpipe`, `swiftshader` or `softpipe` in any case), else `None`.
pub fn software_rasterizer(info: &wgpu::AdapterInfo) -> Option<String> {
    let _ = info;
    todo!("pf.C1d")
}

/// One launch's ladder state: two dead starts within 15 s move down a mode.
pub struct Start {
    _state: (),
}

/// Reads the ladder state of this launch. `forced` wins and is saved; with no folder or with `WGPU_BACKEND` set nothing
/// is read or written.
pub fn begin(data_dir: Option<&Path>, forced: Option<Mode>, version: &'static str) -> Start {
    let _ = (data_dir, forced, version);
    todo!("pf.C1e")
}

impl Start {
    /// The mode this launch starts in.
    pub fn mode(&self) -> Mode {
        todo!("pf.C1f")
    }

    /// Whether the launch runs below the first mode of the ladder.
    pub fn degraded(&self) -> bool {
        todo!("pf.C1f")
    }

    /// Moves down a mode after `error`; false when none is left.
    pub fn step_down(&mut self, error: &str) -> bool {
        let _ = error;
        todo!("pf.C1f")
    }

    /// Records that the window came up in the current mode.
    pub fn confirm(&self) {
        todo!("pf.C1f")
    }

    /// Records a clean end of the launch.
    pub fn finish(&self) {
        todo!("pf.C1f")
    }

    /// Drops this launch's attempt record.
    pub fn abandon(&self) {
        todo!("pf.C1f")
    }

    /// The modes that failed this launch, each with its error.
    pub fn failed(&self) -> &[(Mode, String)] {
        todo!("pf.C1f")
    }

    /// The exit code to relaunch with after `panic` once, marked by the env `CRAFT_GRAPHICS_RELAUNCHED`; `None` when
    /// it already did.
    pub fn relaunch_once(&mut self, panic: &str) -> Option<i32> {
        let _ = panic;
        todo!("pf.C1f")
    }

    /// Clears the saved mode; a failure is returned so the notice shows it and keeps its action.
    pub fn reset_to_default(&self) -> Result<(), String> {
        todo!("pf.C1g")
    }

    /// A handle that runs [`Start::reset_to_default`].
    pub fn resetter(&self) -> Arc<dyn Fn() -> Result<(), String> + Send + Sync> {
        todo!("pf.C1g")
    }
}

/// `args` with `--graphics <mode>` replaced or appended; arguments after `--` stay as they are.
pub fn relaunch_args(args: impl IntoIterator<Item = OsString>, mode: Mode) -> Vec<OsString> {
    let _ = (args, mode);
    todo!("pf.C1h")
}

/// Whether `error` is `eframe::Error::Wgpu`.
pub fn is_graphics_failure(error: &eframe::Error) -> bool {
    let _ = error;
    todo!("pf.C1i")
}
