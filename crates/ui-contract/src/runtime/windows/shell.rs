//! The shell and window info each viewport sees.

use super::host::scale_of;
use super::spec::chrome_of;
use super::{Record, shared};
use crate::runtime::egui::viewports;
use crate::runtime::frame::PerViewport;
#[cfg(feature = "testing")]
use craft_host::target::{Caps, Runtime};
use craft_host::target::{EdgeInsets, Os, ShellInfo, WindowChrome, WindowInfo, WindowKind, WindowState};
use egui::{Context, ViewportId};
use std::sync::Arc;

pub(crate) fn base_shell(ctx: &Context) -> ShellInfo {
    shared(ctx, |shared| shared.shell.clone()).unwrap_or_default()
}

/// Whether the context's shell is the machine's own, as the testing fixtures install it, and no trial chose an OS for
/// it. A test run on a Mac or Windows host with it has the host's pointer hold, which its fake pointer events cannot
/// drive.
#[cfg(feature = "testing")]
pub(crate) fn has_machine_shell(ctx: &Context) -> bool {
    shared(ctx, |shared| shared.machine_shell)
}

/// Records whether the shell `install` kept is the machine's own.
#[cfg(feature = "testing")]
pub(crate) fn set_machine_shell(ctx: &Context, machine: bool) {
    shared(ctx, |shared| shared.machine_shell = machine);
}

/// The app id the app installed, which every OS window carries; empty when it set none.
pub(crate) fn app_id(ctx: &Context) -> String {
    shared(ctx, |shared| shared.app_id.clone())
}

/// The window icon every OS window of the app carries ([`super::follow_app_icon`]); `None` while the app has none,
/// and on macOS.
pub(crate) fn window_icon(ctx: &Context) -> Option<Arc<egui::IconData>> {
    shared(ctx, |shared| shared.window_icon.clone())
}

/// The operating system of the shell: the one source of the key table, the chords shown, the drop operation and
/// the chrome. It does not differ between viewports.
#[doc(hidden)]
pub fn os_of(ctx: &Context) -> Os {
    shared(ctx, |shared| shared.shell.as_ref().map(|shell| shell.os)).unwrap_or_else(|| ShellInfo::default().os)
}

/// Whether what lies behind an OS window shows where the window paints nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SeeThrough {
    /// Always.
    Always,
    /// Where a compositor runs and the graphics driver gives a surface with transparency; the app is not told.
    WithCompositor,
    /// Never: the window is opaque where it paints nothing.
    Never,
}

/// How the window system of the shell shows the unpainted parts of a window. On Windows wgpu's DX12 surface of a window
/// has no transparency.
pub(crate) fn see_through(ctx: &Context) -> SeeThrough {
    match os_of(ctx) {
        Os::Mac => SeeThrough::Always,
        Os::Windows => SeeThrough::Never,
        _ => SeeThrough::WithCompositor,
    }
}

/// Makes the shell run on `os`, as a test of the OS matrix does: the capabilities and the menu placement of a
/// native build follow it, and so does egui's own OS (its text editing keys).
#[cfg(feature = "testing")]
pub(crate) fn set_os(ctx: &Context, os: Os) {
    ctx.set_os(match os {
        Os::Mac => egui::os::OperatingSystem::Mac,
        Os::Windows => egui::os::OperatingSystem::Windows,
        _ => egui::os::OperatingSystem::Nix,
    });
    shared(ctx, |shared| {
        shared.machine_shell = false;
        let root_chrome = shared.root_frame.as_ref().map(chrome_of);
        let shell = shared.shell.get_or_insert_with(ShellInfo::default);
        shell.os = os;
        if shell.runtime == Runtime::Native {
            shell.caps = Caps::native(os);
            if let Some(chrome) = root_chrome {
                std::sync::Arc::make_mut(&mut shell.window).chrome = chrome;
            }
        }
    });
}

/// Makes the root window's frame `chrome`, as a host with that frame reports: a native build's menu placement
/// follows it. The installed decision, when there is one, decides the chrome instead.
#[cfg(feature = "testing")]
pub(crate) fn set_chrome(ctx: &Context, chrome: WindowChrome) {
    shared(ctx, |shared| {
        let shell = shared.shell.get_or_insert_with(ShellInfo::default);
        std::sync::Arc::make_mut(&mut shell.window).chrome = chrome;
    });
}

fn state_of(facts: &viewports::Facts) -> WindowState {
    if facts.fullscreen {
        WindowState::Fullscreen
    } else if facts.minimized {
        WindowState::Minimized
    } else if facts.maximized {
        WindowState::Maximized
    } else {
        WindowState::Normal
    }
}

/// `viewport`'s window facts.
pub(super) fn window_info(ctx: &Context, viewport: ViewportId, base: &ShellInfo) -> WindowInfo {
    let (facts, kind, mut chrome, insets) =
        PerViewport::<Record>::with(ctx, viewport, |record| (record.facts, record.kind, record.chrome, record.insets));
    if viewport == ViewportId::ROOT {
        // A root window over the desktop shows no frame buttons and no resize edges of its own.
        chrome =
            shared(ctx, |shared| if shared.over_desktop { Some(WindowChrome::Native) } else { shared.root_frame.as_ref().map(chrome_of) }).or(chrome);
    }
    let mut info = if viewport == ViewportId::ROOT { (*base.window).clone() } else { WindowInfo::new(WindowKind::Tool) };
    if let Some(kind) = kind {
        info.kind = kind;
    }
    if let Some(chrome) = chrome {
        info.chrome = chrome;
    }
    if let Some(insets) = insets {
        // Measured in AppKit's points, which the interface zoom does not scale.
        let zoom = ctx.zoom_factor().max(f32::EPSILON);
        info.insets = insets;
        info.insets.left /= zoom;
        info.insets.right /= zoom;
    }
    if let Some(facts) = facts {
        info.active = facts.focused;
        info.state = state_of(&facts);
    }
    info
}

/// Whether `viewport`'s window is maximized, as the platform tells it now; the state the window last reported where the
/// platform does not tell. False in full screen. See `WindowHost::maximized_now`.
pub(super) fn maximized_now(ctx: &Context, viewport: ViewportId) -> bool {
    let viewport = crate::runtime::egui::root::target(ctx, viewport);
    let reported = window_info(ctx, viewport, &base_shell(ctx)).state;
    if reported == WindowState::Fullscreen {
        return false;
    }
    let system = shared(ctx, |shared| shared.system.clone());
    let told = system.zip(viewports::title_of(ctx, viewport)).and_then(|(system, title)| system.window_maximized(&title));
    told.unwrap_or(reported == WindowState::Maximized)
}

/// The shell as `viewport` sees it: the OS-level fields from install, the window facts of that viewport.
#[doc(hidden)]
pub fn shell_of(ctx: &Context, viewport: ViewportId) -> ShellInfo {
    let mut shell = base_shell(ctx);
    shell.window = Arc::new(window_info(ctx, viewport, &shell));
    shell
}

/// Stores `facts` as the viewport's window facts and, on macOS where the app draws the title bar, measures the
/// traffic lights for `WindowInfo.insets` (21.2). The measurement is AppKit's, so it runs here, outside every egui lock.
pub(super) fn refresh(ctx: &Context, viewport: ViewportId, facts: viewports::Facts) {
    let mut lights = PerViewport::<Record>::with(ctx, viewport, |record| {
        record.facts = Some(viewports::Facts { zoom: facts.zoom.or_else(|| Some(ctx.zoom_factor())), ..facts });
        std::mem::take(&mut record.lights)
    });
    let lights_over_content = os_of(ctx) == Os::Mac && window_info(ctx, viewport, &base_shell(ctx)).chrome != WindowChrome::Native;
    let insets = lights_over_content
        .then(|| {
            let scale = scale_of(ctx, &facts)?;
            lights.inset(scale, facts.fullscreen, craft_window::mac::os_default, craft_window::mac::measure)
        })
        .map(|inset| {
            let mut insets = EdgeInsets::all(0.0);
            // The lights' room is at the end AppKit lays them out from: the right one under a right-to-left titlebar.
            match inset {
                Some(inset) if inset.lights_right => insets.right = inset.leading,
                Some(inset) => insets.left = inset.leading,
                None => {}
            }
            insets
        });
    PerViewport::<Record>::with(ctx, viewport, |record| {
        record.lights = lights;
        record.insets = insets;
    });
}
