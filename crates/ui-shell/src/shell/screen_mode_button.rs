//! `ScreenModeButton`: the status bar's screen mode button, a flyout of the shell's screen modes.

use super::screen_mode::{ScreenMode, ScreenModeCommands, ScreenModeSet};
use super::words::ShellWords;
use crate::contract::{NoValue, Outcome, Props as _, Show as _};
use crate::primitives::IconSpec;
use crate::rails::{FlyoutButton, FlyoutMarks, RailTool};
use crate::runtime::env::Env;
use craft_behavior::IconId;
use egui::{Response, Ui};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// A flyout button over the screen modes of the shell's set, with `mode` marked: a click, Enter or Space cycles and a
/// pointer Shift+click cycles backwards; a hold, a drag away or a right click lists the modes without cycling, each with
/// its icon and the key of the Cycle command. The face shows the icon of `mode` with the Cycle command's name and
/// tooltip, and the accessible value names `mode`; disabled while Cycle is disabled.
#[must_use = "show the button with `show`"]
#[derive(crate::contract::Pattern)]
pub struct ScreenModeButton {
    mode: ScreenMode,
    hover_opens: bool,
    marks: FlyoutMarks,
}

/// What a [`ScreenModeButton`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct ScreenModeButtonOutput {
    /// The button's response.
    pub response: Response,
}

impl Outcome for ScreenModeButtonOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The icon of `mode`, on the button in that mode and on the mode's row of the list; a different one for each.
fn mode_icon(mode: ScreenMode) -> IconId {
    IconId::new(match mode {
        ScreenMode::Standard => "app_window",
        ScreenMode::FullScreenWithMenuBar => "screen_menu_bar",
        ScreenMode::FullScreen => "corners_out",
        ScreenMode::Focus => "screen_focus",
        ScreenMode::Immersive => "screen_immersive",
    })
}

impl ScreenModeButton {
    /// A button showing `mode` as the current one.
    pub fn new(mode: ScreenMode) -> Self {
        ScreenModeButton { mode, hover_opens: false, marks: FlyoutMarks::Groups }
    }

    /// The modes list as soon as the pointer is over the button (`FlyoutButton::hover_opens`).
    pub fn hover_opens(mut self, on: bool) -> Self {
        self.hover_opens = on;
        self
    }

    /// Whether the button draws the corner triangle (`FlyoutButton::marks`).
    pub fn marks(mut self, marks: FlyoutMarks) -> Self {
        self.marks = marks;
        self
    }

    /// Shows the button in `ui`. The rows are the radio commands of the modes of the shell's [`ScreenModeSet`], which
    /// the shell publishes to its regions (`Panels` outside a shell), so their marks and states come from the shell; the
    /// shell applies whichever command runs.
    pub fn show(self, ui: &mut Ui) -> ScreenModeButtonOutput {
        let env = Env::of(ui);
        let modes = env.get::<ScreenModeSet>().modes();
        let tools: Vec<RailTool<ScreenMode>> =
            modes.iter().map(|mode| RailTool::new(*mode, ScreenModeCommands::of(*mode)).icon(IconSpec::svg(mode_icon(*mode)))).collect();
        // The shell's own word names the button when the Cycle command does not resolve.
        let name = env.words::<ShellWords>().screen_mode.clone();
        let out = FlyoutButton::new(&tools, &self.mode)
            .label(name)
            .hold_selects(false)
            .hover_opens(self.hover_opens)
            .marks(self.marks)
            .click(ScreenModeCommands::Cycle)
            .face_icon(mode_icon(self.mode))
            .click_key_on_rows()
            .current(ScreenModeCommands::of(self.mode))
            .shift_click(ScreenModeCommands::CycleBack)
            .show(ui);
        ScreenModeButtonOutput { response: out.response }
    }
}
