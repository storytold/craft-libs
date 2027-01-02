//! Native clicks obey the frame's window input policy.

use std::cell::RefCell;
use std::rc::Rc;

use craft_menu::{Backend, Builtin, CommandRef, Dispatch, Event, Gate, MenuBar, NativeMenu};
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

#[trial]
fn raw_events_obey_current_gate_without_a_window_host() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut menu = NativeMenu::new(Box::new(Fake(events.clone())));
    let save = CommandRef::new("file.save");
    let key = Event::Key(chord("Cmd+V"));
    let tap = Event::Tap(chord("Cmd+C"));
    let repeat = Event::Repeat(chord("Cmd+Z"));
    let quit = Event::Click(Builtin::Quit.command());
    events.borrow_mut().extend([
        Event::Click(save.clone()),
        key.clone(),
        tap.clone(),
        repeat.clone(),
        quit.clone(),
        Event::Handled(save.clone()),
        Event::Opened,
    ]);
    menu.set_gate(Gate::default().modal(true));
    assert_eq!(menu.poll_raw_events(|_| false), vec![key, tap, repeat, quit]);
    assert!(menu.take_opened());
    assert!(!menu.take_opened());
    assert!(menu.poll_raw_events(|_| false).is_empty(), "events drain once");
    menu.set_gate(Gate::default());
    events.borrow_mut().push(Event::Click(save.clone()));
    assert_eq!(menu.poll_raw_events(|_| false), vec![Event::Click(save)]);
}

#[trial]
fn raw_menu_dismissal_consumes_one_press_and_rearms_after_close() {
    use std::cell::Cell;
    struct Tracking(Rc<Cell<bool>>, Rc<Cell<u32>>);
    impl Backend for Tracking {
        fn sync(&mut self, _: &MenuBar) {}
        fn drain(&mut self) -> Vec<Event> {
            Vec::new()
        }
        fn tracking(&self) -> bool {
            self.0.get()
        }
        fn cancel_tracking(&mut self) {
            self.1.set(self.1.get() + 1);
        }
        fn attach(&mut self, _: Dispatch) {}
    }
    let tracking = Rc::new(Cell::new(true));
    let canceled = Rc::new(Cell::new(0));
    let mut menu = NativeMenu::new(Box::new(Tracking(tracking.clone(), canceled.clone())));
    let press =
        egui::Event::PointerButton { pos: egui::Pos2::ZERO, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE };
    let escape = egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    let movement = egui::Event::PointerMoved(egui::Pos2::ZERO);
    let mut input = egui::RawInput { events: vec![press.clone(), escape.clone(), movement.clone()], ..Default::default() };
    let mut filter = craft_ui::runtime::egui::input_filter::NativeMenuInput::default();
    menu.poll_raw_events(|tracking| filter.dismiss(tracking, &mut input));
    assert_eq!(input.events, vec![movement]);
    assert_eq!(canceled.get(), 1);
    // AppKit still tracking: a second click must reach the app rather than be swallowed.
    input.events = vec![press.clone()];
    menu.poll_raw_events(|tracking| filter.dismiss(tracking, &mut input));
    assert_eq!(input.events, vec![press]);
    tracking.set(false);
    input.events.clear();
    menu.poll_raw_events(|tracking| filter.dismiss(tracking, &mut input));
    tracking.set(true);
    input.events = vec![escape];
    menu.poll_raw_events(|tracking| filter.dismiss(tracking, &mut input));
    assert!(input.events.is_empty());
}
