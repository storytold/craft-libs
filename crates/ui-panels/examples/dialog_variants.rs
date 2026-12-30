//! One dialog, three mounts: the same dialog on a layer, in an OS window of its own, and as a modeless tool
//! (palette) window, each titled through the API, so who owns the title is visible.
//!
//! `cargo run -p craft-ui-panels --example dialog_variants`
//!
//! The layer dialog draws its own title row. The dialog in its own window leaves the title to the OS title bar
//! where the OS draws the window's frame, and draws no row of its own; where the app draws the frame (a tool
//! window's on every system, a dialog window's on Linux) it keeps the row, which is then the window's frame. The
//! tool window is the palette-style variant the API composes from `Dialog::modeless` and `WindowSpec::tool`.

use craft_behavior::placement::Defaults;
use craft_ui_panels::buttons::Button;
use craft_ui_panels::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui_panels::dialog::Dialog;
use craft_ui_panels::display::Text;
use craft_ui_panels::runtime::env::RootEnv;
use craft_ui_panels::runtime::frame::FrameInput;
use craft_ui_panels::runtime::windows::WindowSpec;
use craft_ui_panels::sections::{DialogRole, FooterButton};
use craft_ui_shell::shell::app::{AppSpec, ShellApp, run};
use egui::Ui;

/// The title every mount of the demo's dialog carries.
const TITLE: &str = "Dialog variants";

/// The root window: a button per mount, each opening the same dialog that way.
struct Demo {
    env: RootEnv,
    layer: bool,
    window: bool,
    tool: bool,
}

impl ShellApp for Demo {
    fn frame_input(&mut self) -> FrameInput {
        FrameInput::new(self.env.clone())
    }

    fn ui(&mut self, ui: &mut Ui) {
        Text::new("One dialog, three mounts. Who draws the title?").show(ui);
        if Button::new("Open on a layer").show(ui).clicked() {
            self.layer = true;
        }
        if Button::new("Open in its own window").show(ui).clicked() {
            self.window = true;
        }
        if Button::new("Open as a tool window").show(ui).clicked() {
            self.tool = true;
        }
        let mut layer = self.layer;
        Dialog::new(TITLE)
            .opened(Bind::bound(&mut layer))
            .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
            .show(ui, |ui, _| {
                Text::new("The same body in every mount.").show(ui);
            });
        self.layer = layer;
        let mut window = self.window;
        Dialog::new(TITLE)
            .viewport()
            .opened(Bind::bound(&mut window))
            .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
            .show(ui, |ui, _| {
                Text::new("The same body in every mount.").show(ui);
            });
        self.window = window;
        let mut tool = self.tool;
        Dialog::new(TITLE)
            .modeless()
            .viewport_with(WindowSpec::tool())
            .opened(Bind::bound(&mut tool))
            .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
            .show(ui, |ui, _| {
                Text::new("The same body in every mount.").show(ui);
            });
        self.tool = tool;
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let spec = AppSpec::new("dialog-variants", TITLE, Defaults::new([640.0, 480.0], [480.0, 360.0]));
    run(spec, |_| Demo { env: RootEnv::default(), layer: false, window: false, tool: false })?;
    Ok(())
}
