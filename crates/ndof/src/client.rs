use std::sync::{Arc, Mutex};
use std::time::Instant;

#[cfg(target_os = "linux")]
use super::linux as ndof;
#[cfg(target_os = "windows")]
use super::windows as ndof;
#[cfg(target_os = "macos")]
use craft_appkit::ndof;
pub use ndof::Report;

use super::{FocusedField, Input, NavigationTarget, PanelScroll, Step};

/// Foreground input for one desktop host. Drop before the event loop shuts down.
pub struct Client {
    driver: ndof::Client,
    receiver: Arc<Mutex<Receiver>>,
}

#[derive(Default)]
struct Receiver {
    active: Option<(NavigationTarget, egui::Context)>,
    input: Input,
}

impl Receiver {
    fn report(&mut self, report: Report, spatial: bool) -> Option<egui::Context> {
        match report {
            Report::Device { .. } => self.input = Input::default(),
            #[cfg(target_os = "windows")]
            Report::OpenFailed | Report::Calibrating => self.input = Input::default(),
            Report::Buttons(held) => self.input.buttons(held),
            Report::Axes(axes) => match self.active.as_ref()?.0 {
                NavigationTarget::Canvas(_) if spatial => self.input.spatial(Instant::now(), axes),
                NavigationTarget::Canvas(_) => self.input.axes(Instant::now(), axes),
                // Spatial hosts start scrolling at the pan threshold with either kind of list.
                NavigationTarget::Scroll { .. } if !spatial => self.input.scroll(Instant::now(), axes),
                NavigationTarget::Scroll { .. } | NavigationTarget::EguiScroll { .. } => self.input.fine_scroll(Instant::now(), axes),
            },
            #[cfg(target_os = "macos")]
            _ => return None,
        }
        Some(self.active.as_ref()?.1.clone())
    }

    fn frame(&mut self, ctx: &egui::Context, target: Option<NavigationTarget>) -> Option<Step> {
        if self.active.as_ref().map(|(owner, _)| *owner) != target {
            // Motion and pending presses belong to the old view. The held mask belongs
            // to the device, including while no window is receiving navigation.
            self.input = Input { held: self.input.held, ..Input::default() };
            self.active = target.map(|owner| (owner, ctx.clone()));
            return None;
        }
        target.map(|_| self.input.take(Instant::now()))
    }
}

impl Client {
    /// Connect once. An absent driver leaves the host fully usable.
    pub fn open(app: &str, signature: [u8; 4]) -> Option<Self> {
        Self::connect(app, signature, false, |_| {})
    }

    /// Register a model viewport. The host gets device resets and button masks even while
    /// its bindings dialog is open. This callback runs on the driver thread.
    pub fn open_spatial(app: &str, signature: [u8; 4], buttons: impl Fn(Report) + Send + Sync + 'static) -> Option<Self> {
        Self::connect(app, signature, true, buttons)
    }

    /// Device identifier reported at registration, or zero if the driver provides no ID.
    pub fn device(&self) -> u32 {
        self.driver.device()
    }

    /// Measure neutral input on the Windows reader without writing device settings.
    #[cfg(target_os = "windows")]
    pub fn calibrate(&self) {
        self.driver.calibrate();
    }

    fn connect(app: &str, signature: [u8; 4], spatial: bool, buttons: impl Fn(Report) + Send + Sync + 'static) -> Option<Self> {
        let receiver = Arc::new(Mutex::new(Receiver::default()));
        let events = receiver.clone();
        let mask = if spatial { u32::MAX } else { 3 };
        let result = ndof::Client::open_with_buttons(signature, app, mask, move |report| {
            if !matches!(report, Report::Axes(_)) {
                buttons(report);
            }
            let ctx = {
                let Ok(mut receiver) = events.lock() else { return };
                let Some(ctx) = receiver.report(report, spatial) else { return };
                ctx
            };
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        });
        match result {
            Ok(Some(driver)) => {
                log::info!("{app} 3D mouse client registered (device {:08x})", driver.device());
                Some(Self { driver, receiver })
            }
            Ok(None) => None,
            Err(error) => {
                log::warn!("{app} 3D mouse unavailable: {error}");
                None
            }
        }
    }

    /// Run once per root frame. Focus loss or an owner change discards pending motion,
    /// including a step queued for a native child window that closed before its pass.
    pub fn frame(&self, ctx: &egui::Context, target: Option<NavigationTarget>, field: FocusedField) -> Option<Step> {
        let plugin = ctx.plugin_or_default::<PanelScroll>();
        {
            let mut scroll = plugin.lock();
            scroll.pending = None;
            scroll.focused = Some(field);
        }
        let focused = super::focused(ctx);
        #[cfg(target_os = "windows")]
        self.driver.set_focused(focused);
        let target = target.filter(|_| focused);
        let step = self.receiver.lock().ok()?.frame(ctx, target)?;
        if step.moving {
            ctx.request_repaint();
        }
        step.route(ctx, target?, field)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_buttons_survive_owner_changes_but_pending_presses_do_not() {
        let ctx = egui::Context::default();
        let mut receiver = Receiver::default();
        let first = Some(NavigationTarget::Canvas(1));
        let second = Some(NavigationTarget::Canvas(2));
        receiver.frame(&ctx, first);
        receiver.report(Report::Buttons(1), false);
        receiver.frame(&ctx, second);
        receiver.report(Report::Buttons(3), false);
        assert_eq!(receiver.frame(&ctx, second).map(|s| s.pressed), Some(2));

        receiver.frame(&ctx, None);
        receiver.report(Report::Buttons(2), false);
        receiver.frame(&ctx, first);
        receiver.report(Report::Buttons(3), false);
        assert_eq!(receiver.frame(&ctx, first).map(|s| s.pressed), Some(1));

        receiver.frame(&ctx, None);
        receiver.report(Report::Device { connected: false }, false);
        receiver.frame(&ctx, first);
        receiver.report(Report::Buttons(1), false);
        assert_eq!(receiver.frame(&ctx, first).map(|s| s.pressed), Some(1));
    }
}
