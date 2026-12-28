//! Where focus goes when a dialog opens: one with no text field and no default stop, and one with a field under the
//! root's `DialogFocus`.

use super::{control, focused, id, tap};
use craft_behavior::{Input, NavShape, Roving};
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::focus::{DialogFocus, FocusPolicy, Initial, KeyUse, fill_slot, not_opening_in, opening_in, reserve_slot};
use craft_ui::testing::focus::{Group, Stop, begin_body, end_body, pop_scope, push_scope, register_group, register_stop, widget};
use craft_ui::testing::{Frames, trial};
use egui::{Key, Modifiers, Ui};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

/// The stop a dialog with no field and no default stop focuses when it opens: `body` names its body's stops, `end`
/// the stops after its body (an end region's and a footer's buttons). A name starting with "text" is read-only text
/// that only a press focuses, and one starting with "row" is a child of a collection's row.
fn opens_on(body: &[&str], end: &[&str]) -> Option<egui::Id> {
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        push_scope(ui.ctx(), id("dialog"), FocusPolicy::DIALOG, None);
        begin_body(ui.ctx());
        for name in body {
            if name.starts_with("text") {
                widget(ui, id(name));
                register_stop(ui.ctx(), Stop::new(id(name), KeyUse::of(Input::Text)).press_only());
            } else if name.starts_with("row") {
                widget(ui, id(name));
                register_stop(ui.ctx(), Stop::new(id(name), KeyUse::of(Input::Pointer)).in_group(id("row")));
                register_group(ui.ctx(), Group::new(id("row"), Roving::new(NavShape::Flat)).row(id("rows")));
            } else {
                control(ui, name);
            }
        }
        end_body(ui.ctx());
        for name in end {
            control(ui, name);
        }
        pop_scope(ui.ctx());
    };
    frames.idle(3, &mut show);
    focused(&frames.ctx)
}

/// A dialog with no field and no default stop opens on the first body stop that Tab reaches, past read-only text, and
/// leaves the buttons after its body unfocused when the body has none, so Enter answers nothing nobody chose.
#[trial]
fn a_dialog_with_no_field_or_default_opens_on_its_first_reachable_body_stop() {
    assert_eq!(opens_on(&["list", "new"], &["close"]), Some(id("list")), "the body's first stop takes the focus");
    assert_eq!(opens_on(&["text", "list"], &["close"]), Some(id("list")), "read-only text that Tab passes over does not");
    assert_eq!(opens_on(&["row child", "list"], &["close"]), Some(id("list")), "nor does a row's child, which Tab passes over");
    assert_eq!(opens_on(&[], &["action", "close"]), None, "with nothing in the body, no button after it takes the focus");
}

/// Shows a dialog with `initial` holding a button, a text field and a footer button under a root whose dialogs open as
/// `dialog_focus` says; returns the frames, the dialog and the stop focused once it has opened.
fn field_dialog(dialog_focus: DialogFocus, initial: Initial) -> (Frames, impl FnMut(&mut Ui), Option<egui::Id>) {
    let mut frames = Frames::new();
    let mut root = RootEnv::default();
    root.dialog_focus = dialog_focus;
    frames.root(root);
    let show = move |ui: &mut Ui| {
        push_scope(ui.ctx(), id("dialog"), FocusPolicy::DIALOG.initial(initial), None);
        begin_body(ui.ctx());
        control(ui, "browse");
        widget(ui, id("name"));
        register_stop(ui.ctx(), Stop::new(id("name"), KeyUse::of(Input::Text)).text());
        end_body(ui.ctx());
        control(ui, "ok");
        pop_scope(ui.ctx());
    };
    let mut show = show;
    frames.idle(3, &mut show);
    let opened = focused(&frames.ctx);
    (frames, show, opened)
}

/// Under `DialogFocus::Unfocused` a dialog with the default first focus opens with nothing focused, and the first Tab
/// enters it at its first stop, so the keyboard still reaches every control. A dialog that asks for its field
/// (`Initial::Field`) takes it whatever the root says, and the default root keeps the first-field focus.
#[trial]
fn an_unfocused_root_opens_dialogs_on_nothing_and_tab_enters_them() {
    let (mut frames, mut show, opened) = field_dialog(DialogFocus::Unfocused, Initial::FirstField);
    assert_eq!(opened, None, "the dialog opens with no stop focused");
    tap(&mut frames, Key::Tab, Modifiers::NONE, &mut show);
    assert_eq!(focused(&frames.ctx), Some(id("browse")), "the first Tab enters the dialog at its first stop");
    tap(&mut frames, Key::Tab, Modifiers::NONE, &mut show);
    assert_eq!(focused(&frames.ctx), Some(id("name")), "and the next reaches its field");

    let (_, _, opened) = field_dialog(DialogFocus::Unfocused, Initial::Field);
    assert_eq!(opened, Some(id("name")), "a dialog that asks for its field takes it under the unfocused root");
    let (_, _, opened) = field_dialog(DialogFocus::FirstField, Initial::FirstField);
    assert_eq!(opened, Some(id("name")), "the default root opens a dialog on its first field");
}

/// The stop a dialog of two fields, a button and a footer button opens on under `dialog_focus`, with the stops named
/// in `opening` marked as the ones the dialog opens on (`Stop::opening_stop`).
fn opens_with(dialog_focus: DialogFocus, opening: &[&str]) -> Option<egui::Id> {
    let mut frames = Frames::new();
    let mut root = RootEnv::default();
    root.dialog_focus = dialog_focus;
    frames.root(root);
    let mut show = |ui: &mut Ui| {
        push_scope(ui.ctx(), id("dialog"), FocusPolicy::DIALOG, None);
        begin_body(ui.ctx());
        for (name, text) in [("first", true), ("browse", false), ("second", true)] {
            widget(ui, id(name));
            let keys = KeyUse::of(if text { Input::Text } else { Input::Pointer });
            let stop = Stop::new(id(name), keys);
            let stop = if text { stop.text() } else { stop };
            register_stop(ui.ctx(), if opening.contains(&name) { stop.opening_stop() } else { stop });
        }
        end_body(ui.ctx());
        control(ui, "ok");
        pop_scope(ui.ctx());
    };
    frames.idle(3, &mut show);
    focused(&frames.ctx)
}

/// A dialog opens on the stops marked as its opening ones before its first field: on their first field, else on the
/// first of them. With none marked it opens on its first field, and under `DialogFocus::Unfocused` it still opens on
/// nothing.
#[trial]
fn a_dialog_opens_on_its_opening_stops_before_its_first_field() {
    assert_eq!(opens_with(DialogFocus::FirstField, &[]), Some(id("first")), "with none marked, the first field takes the focus");
    assert_eq!(opens_with(DialogFocus::FirstField, &["second"]), Some(id("second")), "a marked field takes it from the first field");
    assert_eq!(opens_with(DialogFocus::FirstField, &["browse", "second"]), Some(id("second")), "of the marked stops, a field comes first");
    assert_eq!(opens_with(DialogFocus::FirstField, &["browse"]), Some(id("browse")), "a marked control takes it where no field is marked");
    assert_eq!(opens_with(DialogFocus::Unfocused, &["second"]), None, "an unfocused root's dialog still opens on nothing");
}

/// The stop a dialog of fields opens on when `show` registers them between the dialog's first field and its footer.
fn opens_among(show: impl Fn(&mut Ui)) -> Option<egui::Id> {
    let mut frames = Frames::new();
    let field = |ui: &mut Ui, name: &str| {
        widget(ui, id(name));
        register_stop(ui.ctx(), Stop::new(id(name), KeyUse::of(Input::Text)).text());
    };
    let mut dialog = |ui: &mut Ui| {
        push_scope(ui.ctx(), id("dialog"), FocusPolicy::DIALOG, None);
        begin_body(ui.ctx());
        reserve_slot(ui.ctx(), id("slot"));
        field(ui, "first");
        show(ui);
        end_body(ui.ctx());
        control(ui, "ok");
        pop_scope(ui.ctx());
    };
    frames.idle(3, &mut dialog);
    focused(&frames.ctx)
}

/// The stops a run registers inside `opening_in` are the opening ones wherever the pass puts them: a stop moved into
/// a place reserved before the dialog's first field takes the opening focus, not the stop that then stands where the
/// run began. A run inside it that is another row's (`not_opening_in`) leaves the focus to the marked stops around it.
#[trial]
fn opening_stops_are_the_ones_registered_inside_wherever_they_stand() {
    let field = |ui: &mut Ui, name: &str| {
        widget(ui, id(name));
        register_stop(ui.ctx(), Stop::new(id(name), KeyUse::of(Input::Text)).text());
    };
    let moved = opens_among(|ui| {
        field(ui, "second");
        let ctx = ui.ctx().clone();
        opening_in(&ctx, || fill_slot(&ctx, id("slot"), || field(ui, "moved")));
    });
    assert_eq!(moved, Some(id("moved")), "the stop registered inside takes the opening focus from its reserved place");
    let nested = opens_among(|ui| {
        let ctx = ui.ctx().clone();
        opening_in(&ctx, || {
            not_opening_in(&ctx, || field(ui, "nested"));
            field(ui, "own");
        });
    });
    assert_eq!(nested, Some(id("own")), "a stop registered outside the mark is passed over for the marked one after it");
}

/// A marked stop that is a collection row's child is no Tab entry, so the dialog does not open on it: the marked
/// control after it takes the opening focus, and with no other marked stop the dialog opens on its first field.
#[trial]
fn a_marked_child_of_a_collection_row_is_passed_over_as_tab_passes_it() {
    let opens = |marked: &'static [&'static str], text: bool| {
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            push_scope(ui.ctx(), id("dialog"), FocusPolicy::DIALOG, None);
            begin_body(ui.ctx());
            let ctx = ui.ctx().clone();
            let mark = |name: &str, stop: Stop| if marked.contains(&name) { stop.opening_stop() } else { stop };
            widget(ui, id("child"));
            let child =
                if text { Stop::new(id("child"), KeyUse::of(Input::Text)).text() } else { Stop::new(id("child"), KeyUse::of(Input::Pointer)) };
            register_stop(&ctx, mark("child", child.in_group(id("row"))));
            register_group(&ctx, Group::new(id("row"), Roving::new(NavShape::Flat)).row(id("rows")));
            widget(ui, id("name"));
            register_stop(&ctx, Stop::new(id("name"), KeyUse::of(Input::Text)).text());
            widget(ui, id("browse"));
            register_stop(&ctx, mark("browse", Stop::new(id("browse"), KeyUse::of(Input::Pointer))));
            end_body(&ctx);
            control(ui, "ok");
            pop_scope(&ctx);
        };
        frames.idle(3, &mut show);
        focused(&frames.ctx)
    };
    for text in [false, true] {
        assert_eq!(opens(&["child", "browse"], text), Some(id("browse")), "the marked control Tab reaches takes the focus, not the row's child");
        assert_eq!(opens(&["child"], text), opens(&[], text), "with only a row's child marked, the dialog opens as with no mark");
    }
    assert_eq!(opens(&[], false), Some(id("name")), "the first field takes the focus of a dialog with no mark");
}

/// A marked stop in a roving group is entered at the group's arrival member, as Tab enters it. Where that member is
/// read-only text only a press focuses, the dialog does not open on it: it opens as with no mark.
#[trial]
fn a_marked_group_that_arrives_at_read_only_text_leaves_the_focus_to_the_first_field() {
    let opens = |marked: bool| {
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            push_scope(ui.ctx(), id("dialog"), FocusPolicy::DIALOG, None);
            begin_body(ui.ctx());
            let ctx = ui.ctx().clone();
            widget(ui, id("label"));
            register_stop(&ctx, Stop::new(id("label"), KeyUse::of(Input::Text)).press_only().in_group(id("bar")));
            widget(ui, id("pick"));
            let pick = Stop::new(id("pick"), KeyUse::of(Input::Pointer)).in_group(id("bar"));
            register_stop(&ctx, if marked { pick.opening_stop() } else { pick });
            register_group(&ctx, Group::new(id("bar"), Roving::new(NavShape::Flat)));
            widget(ui, id("name"));
            register_stop(&ctx, Stop::new(id("name"), KeyUse::of(Input::Text)).text());
            end_body(&ctx);
            control(ui, "ok");
            pop_scope(&ctx);
        };
        frames.idle(3, &mut show);
        focused(&frames.ctx)
    };
    assert_eq!(opens(false), Some(id("name")), "the first field takes the focus of a dialog with no mark");
    assert_eq!(opens(true), opens(false), "a mark whose group arrives at read-only text changes nothing");
}

/// An opening run ends where its content unwinds: a stop a host registers after it caught the unwind is not marked,
/// so the dialog opens as with no mark.
#[trial]
fn a_stop_registered_after_an_opening_run_unwound_is_not_marked() {
    let opens = |unwinds: bool| {
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            push_scope(ui.ctx(), id("dialog"), FocusPolicy::DIALOG, None);
            begin_body(ui.ctx());
            let ctx = ui.ctx().clone();
            widget(ui, id("name"));
            register_stop(&ctx, Stop::new(id("name"), KeyUse::of(Input::Text)).text());
            if unwinds {
                let unwound = catch_unwind(AssertUnwindSafe(|| opening_in(&ctx, || resume_unwind(Box::new("content unwound")))));
                assert!(unwound.is_err());
            }
            widget(ui, id("later"));
            register_stop(&ctx, Stop::new(id("later"), KeyUse::of(Input::Text)).text());
            end_body(&ctx);
            control(ui, "ok");
            pop_scope(&ctx);
        };
        frames.idle(3, &mut show);
        focused(&frames.ctx)
    };
    assert_eq!(opens(false), Some(id("name")), "the first field takes the focus of a dialog with no mark");
    assert_eq!(opens(true), opens(false), "the field after the unwound run is not one the dialog opens on");
}
