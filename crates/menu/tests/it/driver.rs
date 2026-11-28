//! Native clicks obey the frame's window input policy.

use std::cell::RefCell;
use std::rc::Rc;

use craft_menu::{Backend, Builtin, CommandRef, Dispatch, Event, MenuBar, NativeMenu};
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::frame::{FrameInput, WindowInput, set_input};
use craft_ui::testing::{Frames, trial};

use crate::sample::chord;

struct Fake(Rc<RefCell<Vec<Event>>>);

impl Backend for Fake {
    fn sync(&mut self, _: &MenuBar) {}
    fn drain(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.0.borrow_mut())
    }
    fn attach(&mut self, _: Dispatch) {}
}

#[trial]
fn dropped_window_input_takes_no_native_menu_clicks() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut menu = NativeMenu::new(Box::new(Fake(events.clone())));
    let frames = Frames::new();
    let command = CommandRef::new("file.save");
    for policy in [WindowInput::Dropped, WindowInput::Live] {
        events.borrow_mut().extend([
            Event::Click(command.clone()),
            Event::Click(Builtin::Quit.command()),
            Event::Click(Builtin::Minimize.command()),
            Event::Key(chord("Cmd+V")),
        ]);
        menu.poll(&frames.ctx);
        set_input(&frames.ctx, FrameInput::new(RootEnv::default()).window_input(policy));
        let mut clicks = Vec::new();
        let mut passes = 0;
        let mut output = frames.ctx.run_ui(Default::default(), |ui| {
            passes += 1;
            clicks.extend(menu.take_clicks(ui.ctx()));
            if passes == 1 {
                ui.ctx().request_discard("check a second pass");
            }
        });
        let commands = output.viewport_output.remove(&egui::ViewportId::ROOT).map(|v| v.commands).unwrap_or_default();
        output.textures_delta.clear();
        assert!(passes > 1);
        assert!(commands.contains(&egui::ViewportCommand::Close), "Quit asks the window to close under {policy:?}");
        assert!(commands.contains(&egui::ViewportCommand::Minimized(true)), "Minimize runs under {policy:?}");
        if policy == WindowInput::Dropped {
            assert!(clicks.is_empty());
            assert!(!commands.contains(&egui::ViewportCommand::RequestPaste));
        } else {
            assert_eq!(clicks, std::slice::from_ref(&command));
            assert!(commands.contains(&egui::ViewportCommand::RequestPaste));
        }
    }
}
