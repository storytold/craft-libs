//! Trials of the full-window dialog shell's keys.
#![allow(clippy::panic, clippy::expect_used, reason = "trials assert by panicking")]

use super::FullWindowDialog;
use crate::choice::Checkbox;
use crate::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use crate::runtime::focus::Initial;
use crate::sections::{DialogRole, FooterButton};
use crate::testing::input::key_press;
use crate::testing::{Frames, trial};
use egui::{Key, Modifiers, Ui};
use std::cell::Cell;

/// A wide window too short for the side columns of a full-window dialog.
const SHORT_WINDOW: egui::Vec2 = egui::Vec2::new(1200.0, 60.0);

/// A full-window dialog has no overlay layer; its footer letters follow its own focus scope.
#[trial]
fn a_footer_letter_activates_its_button_in_a_full_window_dialog() {
    let picked = Cell::new(None);
    let mut frames = Frames::new();
    let mut ui = |ui: &mut Ui| {
        let (mut open, mut snap) = (true, false);
        let shown = FullWindowDialog::new("Preferences")
            .opened(Bind::bound(&mut open))
            .initial_focus(Initial::First)
            .buttons([FooterButton::new("Reset", DialogRole::Destructive).letter('r'), FooterButton::new("Close", DialogRole::Cancel)])
            .show(ui, |ui, _| {
                Checkbox::new(Bind::bound(&mut snap)).label("Snap").show(ui);
            });
        if shown.output.picked.is_some() {
            picked.set(shown.output.picked);
        }
    };
    frames.idle(30, &mut ui);
    frames.frame(vec![key_press(Key::R, Modifiers::NONE)], &mut ui);
    frames.idle(2, &mut ui);
    assert_eq!(picked.get(), Some(0), "the letter picks its button");
}

/// In a window too short for its side columns, a full-window dialog keeps its footer layout: its button row already
/// stands across the side column, so the footer content is not moved under it.
#[trial]
fn a_short_full_window_dialog_keeps_its_footer_layout() {
    let across = std::rc::Rc::new(Cell::new(false));
    let seen = std::rc::Rc::clone(&across);
    let mut fixture = crate::testing::Fixture::new(move |ui| {
        let (mut open, mut preview) = (true, true);
        let seen = std::rc::Rc::clone(&seen);
        FullWindowDialog::new("Preferences")
            .opened(Bind::bound(&mut open))
            .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
            .settle_buttons(move |cx, _| {
                if cx.footer_across() {
                    seen.set(true);
                }
            })
            .footer(move |ui, _| {
                Checkbox::new(Bind::bound(&mut preview)).label("Preview").show(ui);
            })
            .sides(|ui, _| {
                for line in 0..30 {
                    crate::display::Text::new(format!("Setting {line}")).show(ui);
                }
            })
            .show(ui, |ui, _| {
                crate::display::Text::new("Canvas").show(ui);
            });
    });
    fixture.window(SHORT_WINDOW).settle();
    assert!(!across.get(), "the footer never stands across");
    let ok = fixture.by_label("OK").expect("OK is shown").rect;
    let preview = fixture.by_label("Preview").expect("Preview is shown").rect;
    assert!(preview.min.y < ok.max.y && preview.max.y > ok.min.y, "the control stays beside the buttons: {preview:?} {ok:?}");
}

/// A wide window for a full-window dialog with side columns.
const WIDE_WINDOW: egui::Vec2 = egui::Vec2::new(1400.0, 700.0);
/// How far two measured edges may differ: half a point of rounding.
const HALF_POINT: f32 = 0.5;
/// How much narrower the column gets at least when the footer narrows.
const NARROWER: f32 = 1.0;

/// The last side column, filling the rest, takes the room a footer wider than it leaves in the side region, so no
/// empty strip stands between the column and the dialog's edge (photocraft#17127); with a narrower footer it goes back
/// to its content's width.
#[trial]
fn a_last_side_column_fills_the_room_a_wider_footer_leaves() {
    use crate::dialog::FullWindowSide;
    let wide_footer = std::rc::Rc::new(Cell::new(true));
    let column = std::rc::Rc::new(Cell::new(egui::Rect::NOTHING));
    let (wide, seen) = (std::rc::Rc::clone(&wide_footer), std::rc::Rc::clone(&column));
    let mut fixture = crate::testing::Fixture::new(move |ui| {
        let mut open = true;
        let mut buttons = vec![FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)];
        if wide.get() {
            buttons.push(FooterButton::new("Save Settings for Later Use", DialogRole::Other).stays_open(true));
            buttons.push(FooterButton::new("Load Settings from a File", DialogRole::Other).stays_open(true));
        }
        let seen = std::rc::Rc::clone(&seen);
        FullWindowDialog::new("Develop")
            .opened(Bind::bound(&mut open))
            .buttons(buttons)
            .sides(move |ui, _| {
                let shown = FullWindowSide::new("Settings").fill_rest().show(ui, |ui, _| {
                    crate::display::Text::new("Exposure").show(ui);
                });
                seen.set(shown.output.response.rect);
            })
            .show(ui, |ui, _| {
                crate::display::Text::new("Canvas").show(ui);
            });
    });
    fixture.window(WIDE_WINDOW).settle();
    let first = fixture.by_label("OK").expect("OK is shown").rect;
    let last = fixture.by_label("Load Settings from a File").expect("the last button is shown").rect;
    let canvas = fixture.by_label("Canvas").expect("the body is shown").rect;
    let filled = column.get();
    assert!(filled.min.x > canvas.max.x, "the column stays beside the body: {filled:?} {canvas:?}");
    let row = first.union(last);
    assert!(
        filled.min.x <= row.min.x + HALF_POINT && filled.max.x >= row.max.x - HALF_POINT,
        "the column spans the footer's button row: {filled:?} {row:?}"
    );

    wide_footer.set(false);
    fixture.settle();
    let narrow = column.get();
    assert!(narrow.width() < filled.width() - NARROWER, "with a narrower footer the column narrows again: {narrow:?} was {filled:?}");
}

/// The sample workspace on a dialog host, run once per frame.
pub(crate) mod hosting {
    use super::super::HostedWorkspace;
    use super::super::stories::{BrushChanged, BrushWorkspace, Flat};
    use crate::contract::Role;
    use crate::dialog::{DialogHost, DialogResult, FieldRefusal, HeldOk, StackDialog};
    use crate::runtime::env::Label;
    use crate::testing::access::AccessTree;
    use crate::testing::focus::key_release;
    use crate::testing::input::key_press;
    use crate::testing::pointer::{click, moved, press, release};
    use crate::testing::{Frames, trial};
    use egui::{Key, Modifiers, Pos2, Rect, Ui};
    use serde_json::json;
    use std::cell::{Cell, RefCell};
    use std::sync::Arc;

    type Hosted = HostedWorkspace<BrushWorkspace>;

    fn workspace() -> Hosted {
        HostedWorkspace::new(BrushWorkspace { brush: 10.0, ..BrushWorkspace::default() }, Arc::new(Flat))
    }

    /// The bounds of the first node with `role`, and `name` when given.
    fn bounds(tree: &AccessTree, role: Role, name: Option<&str>) -> Option<Rect> {
        let key = tree.keys().into_iter().find(|key| tree.role_of(*key) == Some(role) && name.is_none_or(|name| tree.name_of(*key) == Some(name)));
        key.and_then(|key| tree.bounds_of(key))
    }

    /// The centre of the first node with `role`, and `name` when given.
    fn centre(tree: &AccessTree, role: Role, name: Option<&str>) -> Pos2 {
        bounds(tree, role, name).unwrap_or_else(|| panic!("no {role:?} named {name:?}")).center()
    }

    /// Whether the first button named `name` in `tree` is disabled.
    fn disabled(tree: &AccessTree, name: &str) -> bool {
        let key = tree.keys().into_iter().find(|key| tree.role_of(*key) == Some(Role::BUTTON) && tree.name_of(*key) == Some(name));
        tree.is_disabled_key(key.unwrap_or_else(|| panic!("no button named {name:?}")))
    }

    /// The bounds of the workspace dialog in the last frame's tree.
    fn dialog_bounds(frames: &mut Frames) -> Option<Rect> {
        bounds(&frames.tree(), Role::DIALOG, Some("Liquify"))
    }

    #[trial]
    fn a_hosted_workspace_opens_full_window_and_returns_its_result() {
        let host = RefCell::new(DialogHost::new());
        let screen = Cell::new(Rect::NOTHING);
        let mut frames = Frames::new();
        let mut ui = |ui: &mut Ui| {
            screen.set(ui.ctx().content_rect());
            host.borrow_mut().run(ui);
        };
        host.borrow_mut().open(workspace());
        frames.idle(30, &mut ui);
        let tree = frames.tree();
        assert_eq!(bounds(&tree, Role::DIALOG, Some("Liquify")), Some(screen.get()), "the workspace fills the window");

        let slider = centre(&tree, Role::SLIDER, None);
        click(&mut frames, slider, &mut ui);
        let events = host.borrow_mut().get_mut::<Hosted>().expect("still open").take_events();
        let Some(&BrushChanged(size)) = events.last() else { panic!("a click on the slider reports the brush change") };
        assert_ne!(size, 10.0);
        assert!(host.borrow_mut().get_mut::<Hosted>().is_some_and(|hosted| hosted.take_events().is_empty()), "taken events are gone");

        let ok = centre(&tree, Role::BUTTON, Some("OK"));
        click(&mut frames, ok, &mut ui);
        assert_eq!(host.borrow_mut().take::<Hosted>(), Some(DialogResult::Ok(size)), "OK answers the brush size");
        assert!(dialog_bounds(&mut frames).is_none(), "the workspace closed");

        for _ in 0..2 {
            host.borrow_mut().open(workspace());
            frames.idle(10, &mut ui);
            assert!(dialog_bounds(&mut frames).is_some(), "a reopened workspace shows");
            // Each round releases its Escape: a second press with no release between is a repeat.
            frames.frame(vec![key_press(Key::Escape, Modifiers::NONE), key_release(Key::Escape, Modifiers::NONE)], &mut ui);
            frames.idle(2, &mut ui);
            assert_eq!(host.borrow_mut().take::<Hosted>(), Some(DialogResult::Cancel), "Escape cancels");
        }

        host.borrow_mut().open(workspace());
        frames.idle(10, &mut ui);
        let cancel = centre(&frames.tree(), Role::BUTTON, Some("Cancel"));
        click(&mut frames, cancel, &mut ui);
        assert_eq!(host.borrow_mut().take::<Hosted>(), Some(DialogResult::Cancel), "Cancel cancels");
        assert!(host.borrow().stack().is_empty(), "the cancelled workspace leaves the stack");

        // The automation surface reaches the workspace through the host.
        let ctx = frames.ctx.clone();
        let id = host.borrow_mut().open(workspace());
        frames.idle(10, &mut ui);
        assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "brush", json!(42.0)), Ok(()), "the workspace takes its brush");
        frames.idle(2, &mut ui);
        let events = host.borrow_mut().get_mut::<Hosted>().expect("still open").take_events();
        assert_eq!(events, vec![BrushChanged(42.0)], "the next pass reports the automation change once");
        assert_eq!(
            host.borrow_mut().set_json_field(&ctx, id, "size", json!(1.0)),
            Err(FieldRefusal::Unknown.message("size")),
            "an unknown field is refused"
        );
        let fields = host.borrow().open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields);
        assert_eq!(fields, Some(json!({ "brush": 42.0 })), "the fields list the new brush");
        assert!(host.borrow_mut().confirm::<Hosted>(&ctx), "automation answers OK");
        assert_eq!(host.borrow_mut().take::<Hosted>(), Some(DialogResult::Ok(42.0)), "OK answers the brush automation set");
    }

    #[trial]
    fn a_held_ok_files_the_result_until_the_app_answers() {
        let host = RefCell::new(DialogHost::new());
        let rerun = Cell::new(false);
        let mut frames = Frames::new();
        let mut ui = |ui: &mut Ui| {
            host.borrow_mut().run(ui);
            if rerun.get() && ui.ctx().current_pass_index() == 0 {
                ui.ctx().request_discard("the OK frame runs twice");
            }
        };
        let take_ok = |host: &RefCell<DialogHost>| host.borrow_mut().get_mut::<Hosted>().expect("open").take_ok();
        host.borrow_mut().open(workspace().held_ok());
        frames.idle(30, &mut ui);
        let ok = centre(&frames.tree(), Role::BUTTON, Some("OK"));

        // The release runs two passes; only the first has the click.
        frames.frame(vec![moved(ok)], &mut ui);
        frames.frame(vec![press(ok)], &mut ui);
        rerun.set(true);
        let passes = frames.frame(vec![release(ok)], &mut ui);
        rerun.set(false);
        frames.idle(2, &mut ui);
        assert_eq!(passes, 2, "the OK frame ran twice");
        assert_eq!(take_ok(&host), Some(10.0), "OK files its result");
        assert_eq!(take_ok(&host), None, "the filed OK is taken once");
        // `Frames::tree` takes the last frame's tree, so both reads share one.
        let tree = frames.tree();
        assert!(bounds(&tree, Role::DIALOG, Some("Liquify")).is_some(), "the workspace stays shown while the app checks");
        assert_eq!(host.borrow_mut().take::<Hosted>(), None, "a held OK does not finish the workspace");
        assert!(disabled(&tree, "OK"), "OK is disabled while the answer waits");
        click(&mut frames, ok, &mut ui);
        assert_eq!(take_ok(&host), None, "a click on the waiting OK files nothing");

        let reason = Label::from("Nothing to fill");
        host.borrow_mut().get_mut::<Hosted>().expect("open").answer_ok(Err(reason.clone()));
        frames.idle(2, &mut ui);
        assert_eq!(
            host.borrow().get::<Hosted>().and_then(|hosted| hosted.workspace().failed.clone()),
            Some(reason),
            "the refusal reaches the workspace"
        );
        assert!(!disabled(&frames.tree(), "OK"), "a refused OK is enabled again");
        click(&mut frames, ok, &mut ui);
        assert_eq!(take_ok(&host), Some(10.0), "a click on the enabled OK files the result again");

        host.borrow_mut().get_mut::<Hosted>().expect("open").answer_ok(Err(Label::from("Still nothing")));
        let id = host.borrow().get::<Hosted>().map(StackDialog::id).expect("open");
        assert_eq!(host.borrow().held_state(id), Some(HeldOk::Refused(Label::from("Still nothing"))), "the refusal is the held OK's state");
        let ctx = frames.ctx.clone();
        assert!(!host.borrow_mut().confirm::<Hosted>(&ctx), "automation's OK on a held workspace does not close it");
        assert_eq!(host.borrow().held_state(id), Some(HeldOk::Waiting), "automation's OK waits for the app's answer");
        assert_eq!(take_ok(&host), Some(10.0), "automation's OK files the result");

        let revision = || host.borrow().get::<Hosted>().map(|hosted| hosted.workspace().revision).expect("open");
        assert_eq!(revision(), 0);
        host.borrow_mut().get_mut::<Hosted>().expect("open").set_source(Arc::new(Flat));
        frames.idle(2, &mut ui);
        assert_eq!(revision(), 1, "a new source moves the workspace's revision");

        host.borrow_mut().get_mut::<Hosted>().expect("open").answer_ok(Ok(()));
        assert_eq!(host.borrow().held_state(id), Some(HeldOk::Accepted));
        assert!(host.borrow_mut().confirm::<Hosted>(&ctx), "automation's OK finishes an accepted held OK at once");
        assert_eq!(host.borrow_mut().take::<Hosted>(), Some(DialogResult::Ok(10.0)), "the accepted OK finishes with its result");
        frames.idle(2, &mut ui);
        assert!(dialog_bounds(&mut frames).is_none(), "the workspace closed");
    }

    #[trial]
    fn view_commands_fire_inside_a_hosted_workspace() {
        let host = RefCell::new(DialogHost::new());
        let mut frames = Frames::new();
        let mut ui = |ui: &mut Ui| host.borrow_mut().run(ui);
        host.borrow_mut().open(workspace());
        frames.idle(30, &mut ui);
        let zoom = || host.borrow().get::<Hosted>().map(|hosted| hosted.workspace().view.zoom_percent()).expect("open");
        let fitted = zoom();
        frames.frame(vec![key_press(Key::Equals, Modifiers::COMMAND)], &mut ui);
        frames.idle(2, &mut ui);
        assert!(zoom() > fitted, "Cmd+= zooms the workspace's view in: {fitted} -> {}", zoom());
    }
}
