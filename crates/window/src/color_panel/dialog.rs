//! The shared Colors panel with explicit confirmation.

use super::SystemPanelError;

/// A session with Cancel and OK. While it lives, no other session can take the panel.
/// The caller keeps its alpha channel and drops the session after [`Self::confirmed`] answers.
#[derive(Debug)]
pub struct ColorDialog {
    #[cfg(all(feature = "appkit", target_os = "macos"))]
    buttons: Option<dispatch2::MainThreadBound<mac::Buttons>>,
}

#[cfg(all(feature = "appkit", target_os = "macos"))]
mod mac {
    use dispatch2::{DispatchQueue, MainThreadBound};
    use objc2::rc::Retained;
    use objc2::{MainThreadMarker, MainThreadOnly as _};
    use objc2_app_kit::{NSAccessibility as _, NSAutoresizingMaskOptions, NSBezelStyle, NSButton, NSButtonType, NSControlStateValueOn, NSView};
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

    use super::super::{ColorPanel, Owner};
    use super::{ColorDialog, SystemPanelError};

    /// The width of each button, the gap between them and the room around them, in points.
    const BUTTON: f64 = 90.0;
    const GAP: f64 = 12.0;
    const MARGIN: f64 = 16.0;
    const HEIGHT: f64 = 44.0;

    pub(super) struct Buttons {
        session: ColorPanel,
        ok: Retained<NSButton>,
        cancel: Retained<NSButton>,
    }

    impl Buttons {
        fn new(session: ColorPanel, mtm: MainThreadMarker, ok: &str, cancel: &str) -> Self {
            let width = MARGIN * 2.0 + BUTTON * 2.0 + GAP;
            let accessory = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, HEIGHT)));
            let button = |title: &str, key: &str, x: f64| {
                let b = NSButton::initWithFrame(NSButton::alloc(mtm), NSRect::new(NSPoint::new(x, 8.0), NSSize::new(BUTTON, 28.0)));
                b.setButtonType(NSButtonType::PushOnPushOff);
                b.setBezelStyle(NSBezelStyle::Push);
                // The latch lets us poll for a press, but its default accessibility role is a checkbox.
                b.setAccessibilityRole(Some(&NSString::from_str("AXButton")));
                b.setTitle(&NSString::from_str(title));
                b.setKeyEquivalent(&NSString::from_str(key));
                b.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin);
                accessory.addSubview(&b);
                b
            };
            // The platform's order: Cancel, then OK at the end edge.
            let cancel = button(cancel, "\u{1b}", MARGIN);
            let ok = button(ok, "\r", MARGIN + BUTTON + GAP);
            session.panel.setAccessoryView(Some(&accessory));
            Self { session, ok, cancel }
        }
    }

    impl Drop for Buttons {
        fn drop(&mut self) {
            self.session.panel.setAccessoryView(None);
        }
    }

    impl ColorDialog {
        /// Opens on a normalized sRGB colour with the given button labels. An occupied panel stays with its owner.
        pub fn open(rgb: [f32; 3], ok: &str, cancel: &str) -> Result<Self, SystemPanelError> {
            let mtm = MainThreadMarker::new().ok_or(SystemPanelError::NotMainThread)?;
            let session = ColorPanel::acquire(mtm, Owner::dialog()?)?;
            // Claim the panel before setColor sends a colour change to the font panel's responder.
            session.set_rgb(rgb.map(f64::from))?;
            let buttons = Buttons::new(session, mtm, ok, cancel);
            buttons.session.panel.makeKeyAndOrderFront(None);
            Ok(Self { buttons: Some(MainThreadBound::new(buttons, mtm)) })
        }

        /// Whether a dialog owns the panel on this thread, including during colour-change notifications.
        pub fn shown() -> bool {
            Owner::dialog_shown()
        }

        fn buttons(&self) -> Result<&Buttons, SystemPanelError> {
            let mtm = MainThreadMarker::new().ok_or(SystemPanelError::NotMainThread)?;
            Ok(self.buttons.as_ref().ok_or(SystemPanelError::NotOwner)?.get(mtm))
        }

        /// `Some(true)` for OK or Return, `Some(false)` for Cancel, Escape or closing the panel, `None` while waiting.
        pub fn confirmed(&self) -> Option<bool> {
            let buttons = self.buttons().ok()?;
            if buttons.ok.state() == NSControlStateValueOn {
                return Some(true);
            }
            (buttons.cancel.state() == NSControlStateValueOn || !buttons.session.panel.isVisible()).then_some(false)
        }

        /// The current normalized sRGB colour, including before OK is pressed.
        pub fn color(&self) -> Result<[f32; 3], SystemPanelError> {
            #[expect(clippy::cast_possible_truncation, reason = "each channel is in 0..=1")]
            Ok(self.buttons()?.session.rgb()?.map(|c| c as f32))
        }

        /// Updates the colour from an edit outside the panel, such as a screen pick.
        pub fn set(&self, rgb: [f32; 3]) -> Result<(), SystemPanelError> {
            self.buttons()?.session.set_rgb(rgb.map(f64::from))
        }
    }

    impl Drop for ColorDialog {
        fn drop(&mut self) {
            // A worker dropping the dialog must not wait for a main thread that may be joining it.
            if MainThreadMarker::new().is_none() {
                let buttons = self.buttons.take();
                DispatchQueue::main().exec_async(move || drop(buttons));
            }
        }
    }
}

#[cfg(not(all(feature = "appkit", target_os = "macos")))]
impl ColorDialog {
    /// This platform has no system Colors dialog.
    pub fn open(_: [f32; 3], _: &str, _: &str) -> Result<Self, SystemPanelError> {
        Err(SystemPanelError::Unsupported)
    }

    /// No system dialog is shown.
    pub fn shown() -> bool {
        false
    }

    /// No answer is available.
    pub fn confirmed(&self) -> Option<bool> {
        None
    }

    /// No selection is available.
    pub fn color(&self) -> Result<[f32; 3], SystemPanelError> {
        Err(SystemPanelError::Unsupported)
    }

    /// No selection can be made.
    pub fn set(&self, _: [f32; 3]) -> Result<(), SystemPanelError> {
        Err(SystemPanelError::Unsupported)
    }
}
