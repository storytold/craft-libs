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
    receiver: Arc<Mutex<Option<Receiver>>>,
}

struct Receiver {
    target: NavigationTarget,
    ctx: egui::Context,
    input: Input,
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
        let receiver = Arc::new(Mutex::new(None::<Receiver>));
        let events = receiver.clone();
        let mask = if spatial { u32::MAX } else { 3 };
        let result = ndof::Client::open_with_buttons(signature, app, mask, move |report| {
            if !matches!(report, Report::Axes(_)) {
                buttons(report);
            }
            let ctx = {
                let Ok(mut slot) = events.lock() else { return };
                let Some(receiver) = slot.as_mut() else { return };
                match report {
                    Report::Device { .. } => receiver.input = Input::default(),
                    #[cfg(target_os = "windows")]
                    Report::OpenFailed | Report::Calibrating => receiver.input = Input::default(),
                    Report::Buttons(held) => receiver.input.buttons(held),
                    Report::Axes(axes) => match receiver.target {
                        NavigationTarget::Canvas(_) if spatial => receiver.input.spatial(Instant::now(), axes),
                        NavigationTarget::Canvas(_) => receiver.input.axes(Instant::now(), axes),
                        // Spatial hosts start scrolling at the pan threshold with either kind of list.
                        NavigationTarget::Scroll { .. } if !spatial => receiver.input.scroll(Instant::now(), axes),
                        NavigationTarget::Scroll { .. } | NavigationTarget::EguiScroll { .. } => receiver.input.fine_scroll(Instant::now(), axes),
                    },
                    #[cfg(target_os = "macos")]
                    _ => return,
                }
                receiver.ctx.clone()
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
        let step = {
            let mut slot = self.receiver.lock().ok()?;
            let Some(target) = target else {
                *slot = None;
                return None;
            };
            if let Some(receiver) = slot.as_mut().filter(|r| r.target == target) {
                receiver.input.take(Instant::now())
            } else {
                *slot = Some(Receiver { target, ctx: ctx.clone(), input: Input::default() });
                return None;
            }
        };
        if step.moving {
            ctx.request_repaint();
        }
        step.route(ctx, target?, field)
    }
}
