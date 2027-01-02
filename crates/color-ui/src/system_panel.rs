//! The system Colors panel standing in for [`ColorPickerDialog`](crate::ui::ColorPickerDialog).

use std::sync::atomic::{AtomicBool, Ordering};

use craft_theme::Srgba;
use craft_window::color_panel::{self, ColorDialog};

static SYSTEM: AtomicBool = AtomicBool::new(false);

/// Asks to show [`ColorPickerDialog`](crate::ui::ColorPickerDialog) in the system Colors panel with Cancel and OK.
/// Off by default. When the panel is unavailable or in use, the dialog stays in its window.
pub fn use_system_color_panel(on: bool) {
    SYSTEM.store(on, Ordering::Relaxed);
}

/// Whether a dialog owns the panel. Ignore the font panel's `changeColor:` messages during this time.
pub fn system_color_panel_shown() -> bool {
    ColorDialog::shown()
}

pub(crate) fn wanted() -> bool {
    color_panel::available() && SYSTEM.load(Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Answer {
    Ok(Srgba),
    Cancel,
}

#[derive(Debug)]
pub(crate) struct Shown(ColorDialog);

impl Shown {
    pub(crate) fn open(color: Srgba, ok: &str, cancel: &str) -> Option<Shown> {
        ColorDialog::open([color.r, color.g, color.b], ok, cancel).ok().map(Self)
    }

    pub(crate) fn poll(&self) -> Option<Answer> {
        Some(if self.0.confirmed()? { self.color().map_or(Answer::Cancel, Answer::Ok) } else { Answer::Cancel })
    }

    pub(crate) fn color(&self) -> Option<Srgba> {
        let [r, g, b] = self.0.color().ok()?;
        Some(Srgba::rgb(r, g, b))
    }

    pub(crate) fn set(&self, color: Srgba) -> Result<(), color_panel::SystemPanelError> {
        self.0.set([color.r, color.g, color.b])
    }
}
