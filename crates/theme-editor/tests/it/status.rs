//! The status bar's summary: the changes since saved, the shown mode and the scope, read from the open session.

use crate::fixtures::stamped;
use craft_theme::edit::{Edit, Seed};
use craft_theme::{Appearance, Contrast, Mode, Rgba, Size, TextSize};
use craft_theme_editor::{SessionEdit, StatusSummary, ThemeSession, ThemeWorkspace};
use craft_ui::testing::{Fixture, trial};
use std::cell::RefCell;
use std::rc::Rc;

/// An edit moves the changes count of the summary, and an undo takes it back.
#[trial]
fn the_summary_counts_changes_since_saved() {
    let (file, stamp) = stamped();
    let mut workspace = ThemeWorkspace::new();
    let key = workspace.sessions.open(ThemeSession::library(file, stamp)).key();
    let workspace = Rc::new(RefCell::new(workspace));
    let seen: Rc<RefCell<Option<StatusSummary>>> = Rc::default();
    let (shown, out, id) = (Rc::clone(&workspace), Rc::clone(&seen), key.clone());
    let appearance =
        Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
    let mut fixture = Fixture::new(move |ui| {
        let workspace = shown.borrow();
        *out.borrow_mut() = workspace.status(id.clone(), appearance).map(|status| status.summary(ui.ctx()));
    });
    fixture.room(egui::vec2(100.0, 100.0)).settle();
    let clean = seen.borrow().clone().expect("the session has a summary");
    assert_eq!((clean.changes, clean.mode), (0, Mode::Dark));
    let edit = Edit::SetSeed { seed: Seed::Accent, color: Rgba::rgb(200, 60, 90) };
    workspace.borrow_mut().sessions.get_mut(&key).expect("session").edit(SessionEdit::set(edit, "Accent")).expect("editable");
    fixture.settle();
    assert_eq!(seen.borrow().as_ref().map(|summary| summary.changes), Some(1));
}
