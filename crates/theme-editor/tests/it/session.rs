//! The session's edit lifecycle: gestures, single steps, refusals, undo and the dirty state.

use crate::fixtures::library_session;
use craft_behavior::edit_history::Step;
use craft_behavior::{CancelReason, GestureId};
use craft_theme::edit::{Edit, PinSlot};
use craft_theme::{ColorToken, Mode, Rgba, ThemeDef, builtins};
use craft_theme_editor::{EditRefused, SessionEdit, ThemeSession};
use craft_ui::testing::trial;
use std::sync::Arc;

const DRAG: GestureId = GestureId::new(1);

fn pin(color: Rgba) -> Edit {
    Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color }
}

fn begin(session: &mut ThemeSession) {
    session.edit(SessionEdit::begin(DRAG, "Panel colour")).unwrap();
}

fn update(session: &mut ThemeSession, shade: u8) -> Result<(), EditRefused> {
    session.edit(SessionEdit::update(DRAG, pin(Rgba::rgb(shade, shade, shade))))
}

/// The dark `surface.panel` pin of `theme`.
fn panel_pin(theme: &ThemeDef) -> Option<Rgba> {
    theme.pins.dark.colors.get(&ColorToken::SurfacePanel).copied()
}

#[trial]
fn a_drag_is_one_step_and_leaves_no_live_value() {
    let mut session = library_session();
    let start = session.draft().revision();
    begin(&mut session);
    for shade in [10, 20, 30] {
        update(&mut session, shade).unwrap();
        assert_eq!(session.draft().revision(), start, "an update leaves the committed draft");
        assert_eq!(panel_pin(session.shown()), Some(Rgba::rgb(shade, shade, shade)), "the shown theme follows the drag");
    }
    session.edit(SessionEdit::commit(DRAG)).unwrap();
    assert!(session.live().is_none(), "the live value is gone after the commit");
    assert_eq!(panel_pin(session.draft()), Some(Rgba::rgb(30, 30, 30)));
    assert!(session.step(Step::Undo), "the drag is one step");
    assert_eq!(panel_pin(session.draft()), None);
    assert!(!session.can_undo(), "and only one");
}

/// The session's edit event: a drag reports once, at its commit, an undo reports too, and each is taken once.
#[trial]
fn a_commit_and_an_undo_each_report_one_edit() {
    let mut session = library_session();
    begin(&mut session);
    update(&mut session, 10).unwrap();
    assert!(!session.take_edited(), "an update changes no draft");
    session.edit(SessionEdit::commit(DRAG)).unwrap();
    assert!(session.take_edited(), "the commit is an edit");
    assert!(!session.take_edited(), "taken once");
    assert!(session.step(Step::Undo));
    assert!(session.take_edited(), "an undo is an edit");
}

#[trial]
fn a_cancelled_drag_leaves_the_draft_and_no_step() {
    let mut session = library_session();
    let before = Arc::clone(&**session.draft());
    begin(&mut session);
    update(&mut session, 40).unwrap();
    session.edit(SessionEdit::cancel(DRAG, CancelReason::Escape)).unwrap();
    assert!(Arc::ptr_eq(&**session.draft(), &before), "the draft is the one before the drag");
    assert!(Arc::ptr_eq(session.shown(), &before), "and it shows");
    assert!(!session.can_undo(), "a cancel records no step");
}

#[trial]
fn a_refused_update_keeps_the_last_live_value() {
    let mut session = library_session();
    begin(&mut session);
    update(&mut session, 50).unwrap();
    let refused = session.edit(SessionEdit::update(DRAG, pin(Rgba::rgb(1, 2, 3).with_alpha(100))));
    assert!(matches!(refused, Err(EditRefused::Invalid(_))), "a translucent surface pin is refused");
    assert_eq!(panel_pin(session.shown()), Some(Rgba::rgb(50, 50, 50)), "the last valid proposal still shows");
}

#[trial]
fn a_builtin_session_refuses_every_edit() {
    let mut session = ThemeSession::builtin(Arc::new(builtins()[0].clone()));
    let edits = [
        SessionEdit::begin(DRAG, "Panel colour"),
        SessionEdit::update(DRAG, pin(Rgba::rgb(1, 1, 1))),
        SessionEdit::commit(DRAG),
        SessionEdit::cancel(DRAG, CancelReason::Escape),
        SessionEdit::set(pin(Rgba::rgb(1, 1, 1)), "Panel colour"),
    ];
    for edit in edits {
        assert_eq!(session.edit(edit), Err(EditRefused::ReadOnly));
    }
    assert!(!session.is_dirty() && !session.can_undo());
}

#[trial]
fn a_set_is_one_step_and_undo_redo_and_dirty_follow_it() {
    let mut session = library_session();
    assert!(!session.is_dirty());
    session.edit(SessionEdit::set(pin(Rgba::rgb(60, 60, 60)), "Panel colour")).unwrap();
    let edited = Arc::clone(&**session.draft());
    assert!(session.is_dirty(), "dirty after an edit");
    assert!(session.step(Step::Undo));
    assert!(!session.is_dirty(), "clean after the undo");
    assert!(!session.can_undo(), "the set was one step");
    assert!(session.step(Step::Redo));
    assert_eq!(***session.draft(), *edited, "the redo returns the draft");
    assert!(session.is_dirty());
}
