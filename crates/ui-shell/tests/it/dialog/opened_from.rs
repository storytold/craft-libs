//! A dialog a layer's body opens on the window's dialog host shows its popups as children of that layer.

use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::dialog::{DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft_ui::popover::Popover;
use craft_ui::runtime::env::WindowKey;
use craft_ui::shell::{AppShell, WindowDialogs};
use craft_ui::testing::contract::clicked;
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Ui};
use std::cell::Cell;
use std::rc::Rc;

/// A popover on the dialog host; it finishes with Cancel once it closes.
struct StopPopover {
    at: Pos2,
}

impl StackDialog for StopPopover {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("stop popover")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let mut open = true;
        let shown = Popover::new("Stop", Bind::bound(&mut open)).at_point(self.at).show(ui, |ui, _| {
            Button::new("Stop color").show(ui);
        });
        shown.output.closed.map(|_| DialogResult::Cancel)
    }
}

/// Whether the body's popover and the host's popover are open.
#[derive(Default)]
struct Seen {
    gradient: Cell<bool>,
    stop: Cell<bool>,
}

/// A popover in the body of a shell opens a popover on the window's dialog host through `WindowDialogs::with`. A press
/// inside the host's popover is no press outside the body's popover, which stays open; a press away from both closes
/// both.
#[trial]
fn a_dialog_opened_through_window_dialogs_from_a_popover_is_its_child() {
    let seen = Rc::new(Seen::default());
    seen.gradient.set(true);
    let sink = seen.clone();
    let window = WindowKey::new("opened-from");
    let mut fixture = Fixture::new(move |ui| {
        let mut gradient = sink.gradient.get();
        let key = window.clone();
        AppShell::embedded(window.clone())
            .body(|ui, _, _| {
                let at = ui.max_rect().left_top() + egui::vec2(40.0, 40.0);
                Popover::new("Gradient", Bind::bound(&mut gradient)).at_point(at).show(ui, |ui, _| {
                    let edit = Button::new("Edit stop").show(ui);
                    if clicked(&edit) {
                        let next = edit.response.rect.right_top();
                        WindowDialogs::of(ui.ctx(), &key).with(|host| host.open(StopPopover { at: next }));
                    }
                });
                sink.stop.set(WindowDialogs::of(ui.ctx(), &key).with(|host| host.is_open::<StopPopover>()));
            })
            .show(ui, &mut ());
        sink.gradient.set(gradient);
    });
    fixture.settle();
    let edit = fixture.by_label("Edit stop").expect("the body's popover shows its button");
    fixture.click(&edit).settle();
    assert!(seen.stop.get(), "the button opens the host's popover");
    assert!(seen.gradient.get(), "the body's popover stays open while the host's popover opens");

    let inside = fixture.by_label("Stop color").expect("the host's popover shows its button");
    fixture.click(&inside).settle();
    assert!(seen.stop.get(), "a press inside the host's popover leaves it open");
    assert!(seen.gradient.get(), "and is no press outside the body's popover");

    let room = fixture.by_label("Edit stop").expect("the body's popover is still shown").rect;
    let away = Pos2::new(room.min.x - 20.0, room.max.y + 200.0);
    fixture.click_at(away).settle();
    assert!(!seen.stop.get(), "a press away from both closes the host's popover");
    assert!(!seen.gradient.get(), "and the body's popover");
}
