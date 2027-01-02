//! Platforms without an application menu bar: every call does nothing.

use std::convert::Infallible;

use super::{AppMenu, Bar, Handler, Menu, Options, SystemPanelGuard, Wake};

/// No menu bar here, so no menu is ever open.
pub(super) fn menu_tracking() -> bool {
    false
}

/// No menu bar here, so no menu ever begins tracking.
pub(super) fn take_menu_began() -> bool {
    false
}

/// Never built: [`Installed::install`] returns `None`.
pub(super) struct Installed(Infallible);

impl Installed {
    pub(super) fn install(_: &Bar, _: Options, _: Wake) -> Option<Installed> {
        None
    }

    pub(super) fn set_handler(&self, _: Handler) {
        match self.0 {}
    }

    pub(super) fn apply(&mut self, _: &Bar) -> bool {
        match self.0 {}
    }

    pub(super) fn update_in_place(&mut self, _: &Bar) -> bool {
        match self.0 {}
    }

    pub(super) fn failed(&self) -> bool {
        match self.0 {}
    }

    pub(super) fn tracking(&self) -> bool {
        match self.0 {}
    }

    pub(super) fn system_panel_has_keys(&self) -> bool {
        false
    }

    pub(super) fn take_began(&self) -> bool {
        match self.0 {}
    }

    pub(super) fn cancel_tracking(&self) {
        match self.0 {}
    }
}

/// A minimal application menu whose Quit asks the app first. Does nothing here.
pub fn install_app_menu(_app_name: &str, _quit_id: &str, _handler: Handler) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    Ok(())
}

/// [`install_app_menu`] with the titles `menu`. Does nothing here.
pub fn install_app_menu_with(_menu: &AppMenu, _quit_id: &str, _handler: Handler) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    Ok(())
}

/// The platform's own title for the English menu title `english`; `english` here.
pub fn system_title(english: &str) -> String {
    english.to_owned()
}

/// Hide the application. Does nothing here.
pub fn hide_app() {}

/// Hide the other applications. Does nothing here.
pub fn hide_other_apps() {}

/// No native modal panel menu on this platform.
pub(super) fn begin_system_panel(_: &AppMenu, _: &Menu, _: Wake) -> Option<SystemPanelGuard> {
    None
}

pub(super) fn system_panel_active() -> bool {
    false
}
