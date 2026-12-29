//! Trials of the dialog shells' layer behaviour: initial focus, Escape and a closed dialog's keys; and of the prompts
//! on the dialog host: the default answer and the Apply to All box.
#![allow(clippy::panic, clippy::expect_used, reason = "trials assert by panicking")]

use super::{
    Alert, BlockingOverlay, ButtonPlace, Dialog, DialogHost, DialogResult, HostedAlert, HostedUnsavedChangesDialog, PromptChoice, RecoveredDocument,
    RecoveryAnswer, RecoveryDialog, StackDialog, StandardPrompt, UnsavedChangesDialog,
};
use crate::buttons::Button;
use crate::choice::Checkbox;
use crate::contract::{Bind, FooterSlot, Props as _, Role, Show as _, ShowCollection as _, ShowContainer as _};
use crate::display::Text;
use crate::layout::GridFit;
use crate::layout_components::Grid;
use crate::layout_components::Row;
use crate::layout_components::Stack;
use crate::list::{List, ListRow};
use crate::runtime::overlay::CloseReason;
use crate::sections::{DialogRole, FooterButton};
use crate::testing::input::key_press;
use crate::testing::relations::{aligned_left, apart_above, centred_across, grows_with, inside, off_foot, same_column};
use crate::testing::{Fixture, Frames, trial};
use crate::text::TextField;
use craft_behavior::{ColumnWidth, keyed};
use craft_quit::{CloseAnswer, CloseScope};
use egui::{Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

#[trial]
fn escape_closes_a_cancellable_overlay_with_nothing_to_focus() {
    let open = Cell::new(true);
    let mut frames = Frames::new();
    let mut ui = |ui: &mut Ui| {
        let mut now = open.get();
        BlockingOverlay::new("Working").opened(Bind::bound(&mut now)).cancellable(true).show(ui, |_, _| {});
        open.set(now);
    };
    frames.idle(30, &mut ui);
    assert!(open.get(), "the overlay is open");
    frames.frame(vec![key_press(Key::Escape, Modifiers::NONE)], &mut ui);
    frames.idle(2, &mut ui);
    assert!(!open.get(), "Escape closed the overlay though nothing inside takes the focus");
}

/// A least size a caller gives a dialog, unlike the default one.
const GIVEN_LEAST: Vec2 = Vec2::new(300.0, 200.0);

/// The least size a `Dialog::new` has when its caller gives none.
const DEFAULT_LEAST: Vec2 = Vec2::new(240.0, 120.0);

#[trial]
fn a_dialog_that_cannot_be_resized_has_no_least_size_but_one_it_is_given() {
    let least = |dialog: Dialog<'static>| {
        let mut min = None;
        let _ = dialog.overlay(|overlay| {
            min = Some(overlay.size_limits.min);
            overlay
        });
        min
    };
    assert_eq!(least(Dialog::new("Fixed").resizable(false)), Some(Vec2::ZERO));
    assert_eq!(least(Dialog::new("Fixed").overlay(|o| o.min_size(GIVEN_LEAST)).resizable(false)), Some(GIVEN_LEAST));
}

#[trial]
fn a_dialog_made_resizable_on_every_edge_has_no_default_least_size_but_one_it_is_given() {
    let least = |dialog: Dialog<'static>| {
        let mut min = None;
        let _ = dialog.overlay(|overlay| {
            min = Some(overlay.size_limits.min);
            overlay
        });
        min
    };
    assert_eq!(least(Dialog::new("Grown")), Some(DEFAULT_LEAST));
    assert_eq!(least(Dialog::new("Grown").resizable(true)), Some(Vec2::ZERO));
    assert_eq!(least(Dialog::new("Grown").overlay(|o| o.min_size(GIVEN_LEAST)).resizable(true)), Some(GIVEN_LEAST));
}

#[trial]
fn a_footer_button_closes_the_dialog_by_its_role() {
    let run = |label: &str| {
        let seen = std::rc::Rc::new(Cell::new((None, None)));
        let sink = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            let (mut open, mut name) = (true, String::new());
            let shown = Dialog::new("Options")
                .opened(Bind::bound(&mut open))
                .buttons([FooterButton::new("Delete", DialogRole::Destructive), FooterButton::new("Cancel", DialogRole::Cancel)])
                .show(ui, |ui, _| {
                    TextField::new("Name", Bind::bound(&mut name)).show(ui);
                });
            if shown.output.closed.is_some() {
                sink.set((shown.output.closed, shown.output.picked));
            }
        });
        fixture.idle(30);
        let button = fixture.by_label(label);
        assert!(button.is_some(), "the button is shown");
        if let Some(button) = button {
            fixture.click(&button);
        }
        seen.get()
    };
    assert_eq!(run("Cancel"), (Some(CloseReason::Requested), Some(1)), "Cancel closes as requested");
    assert_eq!(run("Delete"), (Some(CloseReason::Activated), Some(0)), "any other button closes as an outcome");
}

#[trial]
fn a_dialog_with_unchanged_fields_shows_close_in_place_of_ok_and_cancel() {
    let run = |changed: bool| {
        let seen = Rc::new(Cell::new((None, None)));
        let sink = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut open = true;
            let shown = Dialog::new("Properties")
                .opened(Bind::bound(&mut open))
                .close_unchanged(true)
                .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
                .show(ui, |_, cx| Dialog::report_changed(cx, changed));
            if shown.output.closed.is_some() {
                sink.set((shown.output.closed, shown.output.picked));
            }
        });
        fixture.idle(30);
        // The title row's close action carries the same name; the footer's button is the last of them.
        let closes: Vec<_> =
            fixture.by_role(Role::BUTTON).into_iter().filter(|target| fixture.tree().name_of(target.node) == Some("Close")).collect();
        let labels = (fixture.by_label("OK").is_some(), fixture.by_label("Cancel").is_some(), closes.len() > 1);
        if let Some(close) = closes.last().filter(|_| !changed) {
            fixture.click(close);
        }
        (labels, seen.get())
    };
    assert_eq!(run(false), ((false, false, true), (Some(CloseReason::Requested), Some(1))), "unchanged: Close, which answers as the Cancel button");
    assert_eq!(run(true).0, (true, true, false), "changed: OK and Cancel");
}

#[trial]
fn a_blocking_overlays_buttons_keep_their_place_after_it_settled() {
    let mut fixture = Fixture::new(|ui| {
        let mut open = true;
        BlockingOverlay::new("Working").opened(Bind::bound(&mut open)).card(true).cancel("Stop").show(ui, |_, _| {});
    });
    fixture.settle();
    let first = fixture.by_label("Stop").map(|button| button.rect);
    assert!(first.is_some(), "the cancel button is shown");
    fixture.idle(10);
    assert_eq!(fixture.by_label("Stop").map(|button| button.rect), first, "the overlay did not move or resize after it settled");
}

/// The width of each footer button by name, after the dialog settled, with a body of `body` text.
fn button_widths(body: &str, names: [&'static str; 3]) -> [f32; 3] {
    let mut frames = Frames::new();
    let mut ui = |ui: &mut Ui| {
        let (mut open, mut snap) = (true, false);
        Dialog::new("Options")
            .opened(Bind::bound(&mut open))
            .buttons(
                names.into_iter().zip([DialogRole::Other, DialogRole::Cancel, DialogRole::Accept]).map(|(name, role)| FooterButton::new(name, role)),
            )
            .show(ui, |ui, _| {
                Checkbox::new(Bind::bound(&mut snap)).label(body.to_owned()).show(ui);
            });
    };
    frames.idle(30, &mut ui);
    let tree = frames.tree();
    names.map(|name| {
        let key = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some(name));
        key.and_then(|key| tree.bounds_of(key)).map_or(0.0, |bounds| bounds.width())
    })
}

#[trial]
fn a_dialog_widens_for_a_footer_wider_than_its_body() {
    let names = ["Discard all changes", "Keep editing", "Save as a new version"];
    let short = button_widths("Sure?", names);
    let long = button_widths(&"A body wider than the three buttons together. ".repeat(6), names);
    assert!(short.iter().all(|width| *width > 0.0), "each button is shown: {short:?}");
    assert_eq!(short, long, "a short body does not squeeze the buttons");
}

/// The settled bounds of the dialog "Options" and of its text, with `text` over a row of `options` buttons.
fn dialog_and_text(text: &str, options: usize) -> (Rect, Rect) {
    let mut frames = Frames::new();
    let mut ui = |ui: &mut Ui| {
        let mut open = true;
        Dialog::new("Options").opened(Bind::bound(&mut open)).buttons([FooterButton::new("OK", DialogRole::Accept)]).show(ui, |ui, _| {
            Text::new(text.to_owned()).show(ui);
            if options > 0 {
                Row::new().show(ui, |ui, _| {
                    for at in 0..options {
                        Button::new(format!("Option {at}")).show(ui);
                    }
                });
            }
        });
    };
    frames.idle(30, &mut ui);
    let tree = frames.tree();
    let rect = |role: Role, name: &str| {
        let key = tree.keys().into_iter().find(|key| tree.role_of(*key) == Some(role) && tree.name_of(*key) == Some(name));
        key.and_then(|key| tree.bounds_of(key))
    };
    match (rect(Role::DIALOG, "Options"), rect(Role::LABEL, text)) {
        (Some(dialog), Some(text)) => (dialog, text),
        shown => panic!("the dialog and its text are shown: {shown:?}"),
    }
}

/// A dialog opens at its least width, however short its content; a paragraph wraps at the dialog's wrap width even
/// where the window has room for it on one line; content that cannot wrap widens the dialog past that width.
#[trial]
fn a_dialogs_paragraphs_wrap_at_its_width_and_wider_content_widens_it() {
    let (short, word) = dialog_and_text("Sure?", 0);
    assert!(short.width() > 4.0 * word.width(), "a one-word dialog opens at the least width, not at its word: {word:?} {short:?}");
    let paragraph = "The document has changes from an earlier run that were saved automatically five minutes ago.";
    let (long, text) = dialog_and_text(paragraph, 0);
    assert!(text.height() > 1.5 * word.height(), "the paragraph wraps although the window could hold it on one line: {word:?} {text:?}");
    assert!(text.max.x <= long.max.x, "the paragraph stays inside the dialog: {text:?} {long:?}");
    let (wide, _) = dialog_and_text("Sure?", 8);
    assert!(wide.width() > long.width() + 1.0, "a row wider than the wrap width widens the dialog: {long:?} {wide:?}");
}

/// The dialog chrome every dialog shares: the body starts apart from the title row's rule and ends apart from the
/// footer, and the buttons stay inside the dialog, off its foot.
#[trial]
fn a_dialogs_body_stands_apart_from_its_header_and_its_footer() {
    let mut frames = Frames::new();
    let mut ui = |ui: &mut Ui| {
        let (mut open, mut snap) = (true, false);
        Dialog::new("Options")
            .opened(Bind::bound(&mut open))
            .buttons([FooterButton::new("Cancel", DialogRole::Cancel), FooterButton::new("OK", DialogRole::Accept)])
            .show(ui, |ui, _| {
                Checkbox::new(Bind::bound(&mut snap)).label("Snap to the grid").show(ui);
            });
    };
    frames.idle(30, &mut ui);
    let tree = frames.tree();
    let rect = |role: Role, name: &str| {
        let key = tree.keys().into_iter().find(|key| tree.role_of(*key) == Some(role) && tree.name_of(*key) == Some(name));
        key.and_then(|key| tree.bounds_of(key))
    };
    let [Some(dialog), Some(title), Some(body), Some(ok)] =
        [rect(Role::DIALOG, "Options"), rect(Role::HEADING, "Options"), rect(Role::CHECK_BOX, "Snap to the grid"), rect(Role::BUTTON, "OK")]
    else {
        panic!("every part is shown");
    };
    assert!(apart_above(title, body), "a space separates the body from the title row's rule: {title:?} {body:?}");
    assert!(apart_above(body, ok), "a space separates the body from the footer: {body:?} {ok:?}");
    assert!(inside(ok, dialog) && off_foot(ok, dialog), "the buttons stay off the dialog's foot: {ok:?} {dialog:?}");
}

#[trial]
fn side_buttons_stand_in_one_column_beside_the_body() {
    let mut frames = Frames::new();
    let mut ui = |ui: &mut Ui| {
        let (mut open, mut snap, mut preview) = (true, false, true);
        Dialog::new("Options")
            .opened(Bind::bound(&mut open))
            .button_place(ButtonPlace::Side)
            .buttons([
                FooterButton::new("Add to Swatches", DialogRole::Other),
                FooterButton::new("Cancel", DialogRole::Cancel),
                FooterButton::new("OK", DialogRole::Accept),
            ])
            .footer(|ui, _| {
                Checkbox::new(Bind::bound(&mut preview)).label("Preview").show(ui);
            })
            .show(ui, |ui, _| {
                Checkbox::new(Bind::bound(&mut snap)).label("Snap to the grid").show(ui);
            });
    };
    frames.idle(30, &mut ui);
    let tree = frames.tree();
    let rect = |name: &str| {
        let key = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some(name));
        key.and_then(|key| tree.bounds_of(key))
    };
    // The body's top is its check box's cell; its label is centred on the box, below the row's top.
    let body = tree
        .keys()
        .into_iter()
        .find(|key| tree.role_of(*key) == Some(Role::CHECK_BOX) && tree.name_of(*key) == Some("Snap to the grid"))
        .and_then(|key| tree.bounds_of(key));
    let [Some(ok), Some(cancel), Some(other), Some(preview), Some(body)] =
        [rect("OK"), rect("Cancel"), rect("Add to Swatches"), rect("Preview"), body]
    else {
        panic!("every part is shown");
    };
    assert!(ok.max.y <= cancel.min.y && cancel.max.y <= other.min.y, "OK, Cancel, then the other button, top to bottom");
    for button in [cancel, other] {
        assert!(same_column(ok, button), "one column, one width: {ok:?} {button:?}");
    }
    assert!(ok.min.x >= body.max.x, "the column stands past the body's end edge");
    assert!(grows_with(body.min.y, ok.min.y) && ok.min.y <= body.center().y, "the column starts at the body's top: {ok:?} {body:?}");
    assert!(preview.min.y >= other.max.y, "the footer content sits under the buttons");
}

#[trial]
fn a_dialog_opens_on_its_first_field_else_its_default_button() {
    let focus_on_open = |field: bool, buttons: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let (mut open, mut name, mut on) = (true, String::new(), false);
            let mut dialog = Dialog::new("Options").opened(Bind::bound(&mut open));
            if buttons {
                dialog = dialog.buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)]);
            }
            dialog.show(ui, |ui, _| {
                Checkbox::new(Bind::bound(&mut on)).label("Snap").show(ui);
                if field {
                    TextField::new("Name", Bind::bound(&mut name)).show(ui);
                }
            });
        });
        fixture.idle(30);
        let focused = crate::testing::access::focused_key(fixture.tree());
        ["Name", "OK", "Snap"].into_iter().find(|label| fixture.by_label(label).is_some_and(|target| target.node == focused))
    };
    assert_eq!(focus_on_open(true, true), Some("Name"), "the first field takes the focus though a check box comes first");
    assert_eq!(focus_on_open(false, true), Some("OK"), "without a field the default button takes it");
    assert_eq!(focus_on_open(false, false), Some("Snap"), "without either the first control takes it");
}

/// A dialog that holds a list and two buttons, with no field and no default button, opens with a control inside it
/// focused, and Escape gives the focus back to the button that opened it.
#[trial]
fn a_dialog_with_no_field_or_default_takes_the_focus_and_escape_returns_it_to_the_opener() {
    const ROWS: [&str; 2] = ["First", "Second"];
    let open = Rc::new(Cell::new(false));
    let opener = Rc::new(Cell::new(egui::Id::NULL));
    let (seen, shown) = (Rc::clone(&open), Rc::clone(&opener));
    let mut fixture = Fixture::new(move |ui| {
        shown.set(Button::new("Open Presets").show(ui).response.id);
        let mut now = seen.get();
        Dialog::new("Presets").opened(Bind::bound(&mut now)).show(ui, |ui, _| {
            List::new("Presets list").natural_height(true).show_items(ui, &keyed(&ROWS, |row| *row), &mut |key, _| ListRow::new(key.to_string()));
            Row::new().show(ui, |ui, _| {
                Button::new("New").show(ui);
                Button::new("Delete").show(ui);
            });
        });
        seen.set(now);
    });
    fixture.settle();
    crate::runtime::focus::request(fixture.ctx(), crate::runtime::focus::FocusTarget::Id(opener.get()));
    fixture.settle();
    assert!(crate::testing::focus::is_focused(fixture.ctx(), opener.get()), "the opener has the focus");
    open.set(true);
    fixture.settle();
    let focused = crate::testing::access::focused_key(fixture.tree());
    let inside = ["Presets list", "First", "Second", "New", "Delete"];
    let on = inside.into_iter().find(|label| fixture.by_label(label).is_some_and(|target| target.node == focused));
    assert!(on.is_some(), "a control inside the dialog has the focus");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(!open.get(), "Escape closed the dialog");
    assert!(crate::testing::focus::is_focused(fixture.ctx(), opener.get()), "the focus is back on the opener");
}

/// A dialog host showing `dialog` in a fixture, once the dialog settled.
fn hosted<D: StackDialog>(dialog: D) -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    host.borrow_mut().open(dialog);
    fixture.idle(30);
    (host, fixture)
}

#[trial]
fn hosted_alert_can_keep_escape_without_taking_away_confirmation() {
    for key in [Some(Key::Enter), Some(Key::Space), None] {
        let alert = Alert::new("Import connection", "No device is available.").close_on_escape(false).show_close_button(false);
        let (host, mut fixture) = hosted(HostedAlert::new(alert));
        let ok = fixture.by_label("OK").expect("the acknowledgement is available");
        assert!(fixture.by_label("Close").is_none(), "the alert has no title-bar close button");
        assert_eq!(fixture.tree().focused_key(), ok.node);
        for _ in 0..2 {
            fixture.key(Key::Escape, Modifiers::NONE).idle(2);
            assert!(host.borrow().get::<HostedAlert>().is_some(), "Escape keeps the alert open");
            assert!(host.borrow_mut().take::<HostedAlert>().is_none(), "Escape does not acknowledge the alert");
            assert_eq!(fixture.tree().focused_key(), ok.node);
        }
        if let Some(key) = key {
            fixture.key(key, Modifiers::NONE).idle(2);
        } else {
            fixture.click(&ok).idle(2);
        }
        assert!(matches!(host.borrow_mut().take::<HostedAlert>(), Some(DialogResult::Ok(()))));
    }
    let alert = Alert::new("Default alert", "The ordinary alert still closes on Escape.");
    let (host, mut fixture) = hosted(HostedAlert::new(alert));
    assert!(fixture.by_label("Close").is_some(), "the ordinary alert keeps its title-bar close button");
    fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    assert!(matches!(host.borrow_mut().take::<HostedAlert>(), Some(DialogResult::Ok(()))));
}

/// The choice a hosted `prompt` answers to `key`; Cancel when the host reports the dialog cancelled.
fn prompt_answer_to(prompt: StandardPrompt, key: Key) -> Option<PromptChoice> {
    let (host, mut fixture) = hosted(prompt);
    fixture.key(key, Modifiers::NONE).idle(2);
    let result = host.borrow_mut().take::<StandardPrompt>();
    result.map(|result| match result {
        DialogResult::Ok(answer) => answer.choice,
        DialogResult::Cancel => PromptChoice::Cancel,
    })
}

/// A prompt asking to open a link: Open (Proceed) and Cancel.
fn link_prompt() -> StandardPrompt {
    StandardPrompt::custom("Open the link “https://example.com”?").button(PromptChoice::Proceed, "Open").button(PromptChoice::Cancel, "Cancel")
}

#[trial]
fn enter_answers_a_prompts_chosen_default() {
    let safe = || link_prompt().default_choice(PromptChoice::Cancel);
    assert_eq!(prompt_answer_to(safe(), Key::Enter), Some(PromptChoice::Cancel), "Enter answers the chosen default, so it opens no link");
    assert_eq!(prompt_answer_to(safe(), Key::Escape), Some(PromptChoice::Cancel), "Escape still cancels");
    assert_eq!(prompt_answer_to(link_prompt(), Key::Enter), Some(PromptChoice::Proceed), "without a chosen default Enter proceeds");
    let missing = link_prompt().default_choice(PromptChoice::Alternate);
    assert_eq!(prompt_answer_to(missing, Key::Enter), Some(PromptChoice::Proceed), "a default with no button leaves Proceed the default");
}

/// Shows `dialog` on a dialog host, ticks its "Apply to All" box when `tick` and the box shows, and presses the first
/// button of `accept` that is shown. Whether the box showed, and the host's result.
fn ticked_and_accepted<D: StackDialog>(dialog: D, tick: bool, accept: &[&str]) -> (bool, Option<DialogResult<D::Result>>) {
    let (host, mut fixture) = hosted(dialog);
    let offered = fixture.by_label("Apply to All");
    if let (true, Some(apply)) = (tick, &offered) {
        fixture.click(apply).idle(2);
    }
    let button = accept.iter().find_map(|label| fixture.by_label(label)).expect("the accepting button is shown");
    fixture.click(&button).idle(2);
    let result = host.borrow_mut().take::<D>();
    (offered.is_some(), result)
}

#[trial]
fn apply_to_all_shows_only_with_several_documents_and_rides_the_answer() {
    let save = ["Save"];
    let unsaved = |remaining: usize, closes_several: bool, tick: bool| {
        let question = UnsavedChangesDialog::new(CloseScope::Close, "poster.pdf").remaining(remaining).closes_several(closes_several);
        let (offered, result) = ticked_and_accepted(HostedUnsavedChangesDialog::new(question), tick, &save);
        match result {
            Some(DialogResult::Ok(answer)) => (offered, answer.answer, answer.apply_to_all),
            other => panic!("the dialog answers Save: {other:?}"),
        }
    };
    assert_eq!(unsaved(1, false, true), (false, CloseAnswer::Save, false), "one document: no box, and the answer applies to it alone");
    assert_eq!(unsaved(3, false, true), (true, CloseAnswer::Save, true), "several documents: the ticked box rides the answer");
    assert_eq!(unsaved(3, false, false), (true, CloseAnswer::Save, false), "an unticked box leaves the answer to this document");
    assert_eq!(unsaved(1, true, true), (true, CloseAnswer::Save, true), "the last document of a command that closes several: the box still shows");
    let recovery = |remaining: usize, tick: bool| {
        let document = RecoveredDocument::new("poster", "poster.pdf", Duration::from_secs(300));
        let (offered, result) = ticked_and_accepted(RecoveryDialog::new(document).remaining(remaining), tick, &["Recover"]);
        match result {
            Some(DialogResult::Ok(choice)) => (offered, choice.answer, choice.apply_to_all),
            other => panic!("the dialog answers Recover: {other:?}"),
        }
    };
    assert_eq!(recovery(1, true), (false, RecoveryAnswer::Recover, false), "one document: no box");
    assert_eq!(recovery(3, true), (true, RecoveryAnswer::Recover, true), "several documents: the ticked box rides the answer");
}

/// A progress overlay shows a spinner beside its message on its card, is named by the message, and its Cancel makes
/// Escape close it.
#[trial]
fn a_progress_overlay_shows_a_spinner_and_its_message_and_escape_cancels_it() {
    let open = std::rc::Rc::new(Cell::new(true));
    let seen = std::rc::Rc::clone(&open);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = seen.get();
        BlockingOverlay::new("Working").opened(Bind::bound(&mut now)).message("Exporting 24 pages").cancel("Stop").show(ui, |_, _| {});
        seen.set(now);
    });
    fixture.settle();
    let spinner = std::any::type_name::<crate::display::Spinner>();
    assert!(!fixture.styles_of(spinner).is_empty(), "the card shows a spinner");
    assert!(fixture.texts().iter().any(|run| run.text == "Exporting 24 pages"), "the card shows the message");
    assert!(fixture.by_label("Exporting 24 pages").is_some(), "the message names the overlay");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.settle();
    assert!(!open.get(), "Escape closed the overlay that has a Cancel button");
}

/// A dialog whose buttons stand in its body (`ButtonPlace::Body`) shows them in the slot its body keeps, in the
/// column's role order, and keeps their keys: Enter is OK and Escape cancels.
#[trial]
fn body_buttons_stand_in_the_slot_the_body_keeps_and_keep_their_keys() {
    const COLUMNS: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::Content];
    let run = |key: Option<Key>| {
        let seen = std::rc::Rc::new(Cell::new((None, None)));
        let sink = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            let (mut open, mut snap, mut rulers) = (true, false, true);
            let shown = Dialog::new("Options")
                .opened(Bind::bound(&mut open))
                .button_place(ButtonPlace::Body)
                .close_on_enter(true)
                .buttons([
                    FooterButton::new("Add to Swatches", DialogRole::Other).stays_open(true),
                    FooterButton::new("Cancel", DialogRole::Cancel),
                    FooterButton::new("OK", DialogRole::Accept),
                ])
                .show(ui, |ui, _| {
                    Grid::new(COLUMNS).fit(GridFit::Fixed).show(ui, |ui, _| {
                        Text::new("Lines every 10 mm").show(ui);
                        let _ = FooterSlot::new().show(ui);
                        // A labelled control in a grid takes a cell for its label: each check box is a row, one cell.
                        Row::new().show(ui, |ui, _| Checkbox::new(Bind::bound(&mut snap)).label("Snap to the grid").show(ui));
                        Row::new().show(ui, |ui, _| Checkbox::new(Bind::bound(&mut rulers)).label("Show rulers").show(ui));
                    });
                });
            if shown.output.closed.is_some() {
                sink.set((shown.output.closed, shown.output.picked));
            }
        });
        fixture.idle(30);
        if let Some(key) = key {
            fixture.key(key, Modifiers::NONE);
            fixture.settle();
        }
        (fixture, seen.get())
    };
    let (fixture, _) = run(None);
    let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect;
    let (ok, cancel, other, snap, rulers) = (rect("OK"), rect("Cancel"), rect("Add to Swatches"), rect("Snap to the grid"), rect("Show rulers"));
    let dialog = fixture.by_role(Role::DIALOG).into_iter().next().expect("the dialog is shown").rect;
    assert!(ok.max.y <= cancel.min.y && cancel.max.y <= other.min.y, "OK, Cancel, then the other button, top to bottom");
    for button in [cancel, other] {
        assert!(same_column(ok, button), "one column, one width: {ok:?} {button:?}");
    }
    assert!(ok.min.x >= snap.max.x, "the buttons head the second column, past the first: {ok:?} {snap:?}");
    assert!(aligned_left(ok, rulers), "the buttons start at the second column's edge: {ok:?} {rulers:?}");
    assert!(other.max.y <= rulers.min.y, "the buttons stand over the second column's controls: {other:?} {rulers:?}");
    assert!(inside(ok, dialog) && inside(other, dialog), "the buttons are inside the dialog");
    assert_eq!(run(Some(Key::Enter)).1, (Some(CloseReason::Activated), Some(2)), "Enter picks OK");
    let (escaped, _) = run(Some(Key::Escape)).1;
    assert_eq!(escaped, Some(CloseReason::Escape), "Escape cancels");
}

/// A fixture that shows a dialog "Options" while `open` is set, with `body` inside it.
fn dialog_fixture(open: &std::rc::Rc<Cell<bool>>, make: impl Fn(Dialog<'_>) -> Dialog<'_> + 'static, body: impl Fn(&mut Ui) + 'static) -> Fixture {
    let shown = std::rc::Rc::clone(open);
    Fixture::new(move |ui| {
        let mut now = shown.get();
        if now {
            make(Dialog::new("Options").opened(Bind::bound(&mut now))).show(ui, |ui, _| body(ui));
        }
        shown.set(now);
    })
}

/// Closes the dialog of `fixture` for a pass and opens it again.
fn reopen(fixture: &mut Fixture, open: &std::rc::Rc<Cell<bool>>) {
    open.set(false);
    fixture.idle(3);
    open.set(true);
    fixture.settle();
}

#[trial]
fn a_reopened_dialog_focuses_its_first_enabled_field_again() {
    let open = std::rc::Rc::new(Cell::new(true));
    let mut fixture = dialog_fixture(
        &open,
        |dialog| dialog,
        |ui| {
            let (mut first, mut second) = (String::new(), String::new());
            TextField::new("First", Bind::bound(&mut first)).enabled(false).show(ui);
            TextField::new("Second", Bind::bound(&mut second)).show(ui);
        },
    );
    fixture.settle();
    let on_second = |fixture: &Fixture| {
        let second = fixture.by_label("Second").expect("the second field is shown");
        crate::testing::access::focused_key(fixture.tree()) == second.node
    };
    assert!(on_second(&fixture), "the first enabled field takes the focus, not the disabled one before it");
    reopen(&mut fixture, &open);
    assert!(on_second(&fixture), "and takes it again after a reopen");
}

/// The window of the title-band trial: room around the dialog to move it in.
const BAND_ROOM: Vec2 = Vec2::new(900.0, 700.0);
/// Where a drag in the body starts, from the middle of the inner edge of the dialog's bottom grip: inside the body, far
/// from the title.
const IN_BODY: Vec2 = Vec2::new(0.0, -6.0);
/// The drag that starts in the body.
const BODY_DRAG: Vec2 = Vec2::new(60.0, 40.0);
/// The drag of the title band.
const BAND_DRAG: Vec2 = Vec2::new(80.0, 50.0);
/// A drag of the title band far past every edge of the window.
const PAST_THE_EDGE: Vec2 = Vec2::new(5000.0, 5000.0);
/// The window of the tall-body trial: lower than the body.
const SHORT_ROOM: Vec2 = Vec2::new(600.0, 320.0);
/// One wheel turn down the body.
const WHEEL_DOWN: Vec2 = Vec2::new(0.0, -400.0);
/// The width of a window with room for four side buttons in a row.
const WIDE: f32 = 1200.0;
/// The height of a window too short for a column of four side buttons.
const SHORT_HEIGHT: f32 = 140.0;
/// The height of a window with room for a column of four side buttons.
const TALL_HEIGHT: f32 = 600.0;
/// A window too short for the column of side buttons and wide enough for their row.
const SHORT_WIDE: Vec2 = Vec2::new(WIDE, SHORT_HEIGHT);
/// A window with room for the column of side buttons.
const TALL_WIDE: Vec2 = Vec2::new(WIDE, TALL_HEIGHT);
/// A window too short for the column of side buttons and for a paragraph's one line beside their row.
const PARAGRAPH_ROOM: Vec2 = Vec2::new(640.0, SHORT_HEIGHT);
/// A window too short for the column of side buttons with two footer checkboxes under it.
const TWO_CHECKS_ROOM: Vec2 = Vec2::new(WIDE, 180.0);
/// A window too short for the column of side buttons and too narrow for their row.
const NARROW_ROOM: Vec2 = Vec2::new(240.0, SHORT_HEIGHT);
/// A window too short for the column of side buttons and too narrow for a row of long labels.
const MEDIUM_ROOM: Vec2 = Vec2::new(800.0, SHORT_HEIGHT);
/// The room a window has past the dialog's width in a tall window.
const PAST_THE_DIALOG: f32 = 8.0;
/// How far two measured edges or widths may differ: half a point of rounding.
const HALF_POINT: f32 = 0.5;
/// How much narrower one-letter labels make a row of four side buttons, at least.
const SHORTER_ROW: f32 = 12.0;

/// How far the dialog's edge grips reach in from its edges.
fn grip_reach(fixture: &Fixture) -> f32 {
    crate::style::StyleCx::with_root(fixture.ctx(), |cx| crate::contract::grip_band(cx.tokens))
}

/// The point a drag in the body of `dialog` starts at, above its bottom grip.
fn in_body(fixture: &Fixture, dialog: Rect) -> Pos2 {
    dialog.center_bottom() - Vec2::new(0.0, grip_reach(fixture)) + IN_BODY
}

#[trial]
fn a_dialog_moves_by_its_title_band_stays_on_screen_and_reopens_where_left() {
    let open = std::rc::Rc::new(Cell::new(true));
    let mut fixture = dialog_fixture(
        &open,
        |dialog| dialog.remember(crate::contract::SaveKey::new("trial.dialog-band")),
        |ui| {
            Text::new("Body text").show(ui);
        },
    );
    fixture.room(BAND_ROOM);
    fixture.settle();
    let dialog = |fixture: &Fixture| fixture.by_role(Role::DIALOG).into_iter().next().expect("the dialog is shown").rect;
    let band = |fixture: &Fixture| {
        fixture.by_role(Role::HEADING).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Options")).expect("the title band")
    };
    let start = dialog(&fixture);
    assert!(centred_across(start, fixture.ctx().content_rect()), "the dialog opens centred across the window");

    let from = in_body(&fixture, start);
    fixture.drag_at(from, BODY_DRAG).settle();
    assert_eq!(dialog(&fixture), start, "a drag that starts in the body moves nothing");

    let title = band(&fixture);
    fixture.drag(&title, BAND_DRAG).settle();
    let moved = dialog(&fixture);
    assert_eq!(moved.min - start.min, BAND_DRAG, "a drag of the band moves the dialog by it");

    let title = band(&fixture);
    fixture.drag(&title, PAST_THE_EDGE).settle();
    let screen = fixture.ctx().content_rect();
    assert!(screen.contains_rect(dialog(&fixture)), "a drag past the edge stops at it: {:?} in {screen:?}", dialog(&fixture));

    for _ in 0..8 {
        fixture.key(Key::Tab, Modifiers::NONE);
    }
    let band_node = band(&fixture).node;
    assert_ne!(crate::testing::access::focused_key(fixture.tree()), band_node, "the title band is no Tab stop");

    let left = dialog(&fixture);
    reopen(&mut fixture, &open);
    assert_eq!(dialog(&fixture), left, "a reopen under the same key starts where the dialog was left");
}

/// The dialog moves by its whole top strip, as a title bar does: a drag in the frame's padding above the title, or
/// beside it at either side, moves it too, not only a drag on the title's line (photocraft#17112).
#[trial]
fn a_dialog_moves_by_the_padding_around_its_title() {
    let open = std::rc::Rc::new(Cell::new(true));
    let mut fixture = dialog_fixture(
        &open,
        |dialog| dialog,
        |ui| {
            Text::new("Body text").show(ui);
        },
    );
    fixture.room(BAND_ROOM);
    fixture.settle();
    let dialog = |fixture: &Fixture| fixture.by_role(Role::DIALOG).into_iter().next().expect("the dialog is shown").rect;
    let title = |fixture: &Fixture| {
        let band = fixture.by_role(Role::HEADING).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Options"));
        band.expect("the title band").rect
    };
    let start = dialog(&fixture);
    let line = title(&fixture);
    let padding = crate::runtime::env::Env::of_root(fixture.ctx()).tokens.space.pad.dialog;
    assert!(line.top() - start.top() >= padding, "the title lies inside the frame's padding: {line:?} in {start:?}");
    // Beside the title, between the side grips and the title.
    let grip = grip_reach(&fixture);
    let points = [
        ("above the title", Pos2::new(line.center().x, (start.top() + line.top()) / 2.0)),
        ("before the title", Pos2::new((start.left() + grip + line.left()) / 2.0, line.center().y)),
        ("after the title", Pos2::new((line.right() + start.right() - grip) / 2.0, line.center().y)),
    ];
    for (what, at) in points {
        let before = dialog(&fixture);
        let at = at + (before.min - start.min);
        fixture.drag_at(at, BAND_DRAG).settle();
        assert_eq!(dialog(&fixture).min - before.min, BAND_DRAG, "a drag in the padding {what} moves the dialog");
    }
    let before = dialog(&fixture);
    fixture.drag_at(in_body(&fixture, before), BODY_DRAG).settle();
    assert_eq!(dialog(&fixture), before, "a drag that starts in the body still moves nothing");
}

#[trial]
fn a_tall_body_scrolls_under_a_footer_that_stays_in_view() {
    let open = std::rc::Rc::new(Cell::new(true));
    let mut fixture = dialog_fixture(
        &open,
        |dialog| dialog.buttons([FooterButton::new("OK", DialogRole::Accept)]),
        |ui| {
            for line in 0..60 {
                Text::new(format!("Line {line}")).show(ui);
            }
        },
    );
    fixture.room(SHORT_ROOM);
    fixture.settle();
    let first = |fixture: &Fixture| fixture.by_label("Line 0").map(|target| target.rect);
    let at_top = first(&fixture).expect("the first line is shown");
    let screen = fixture.ctx().content_rect();
    let ok = fixture.by_label("OK").expect("the footer is shown").rect;
    assert!(screen.contains_rect(ok), "the footer stays inside the short window: {ok:?} in {screen:?}");
    assert!(fixture.by_label("Line 59").is_none_or(|last| !screen.contains_rect(last.rect)), "the body does not all fit: it scrolls");

    let over = fixture.by_role(Role::DIALOG).into_iter().next().expect("the dialog is shown").rect.center();
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: WHEEL_DOWN,
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    };
    fixture.frame(vec![egui::Event::PointerMoved(over), wheel]).settle();
    assert_ne!(first(&fixture), Some(at_top), "the wheel scrolled the body");
    assert!(screen.contains_rect(fixture.by_label("OK").expect("the footer is shown").rect), "the footer stays in view while the body scrolls");

    reopen(&mut fixture, &open);
    assert_eq!(first(&fixture), Some(at_top), "a reopen starts at the top");
}

/// A window too short for the column of side buttons: every button stays inside the window, and the body scrolls.
#[trial]
fn side_buttons_stay_in_a_window_shorter_than_their_column() {
    let open = std::rc::Rc::new(Cell::new(true));
    let labels = ["OK", "Cancel", "Copy", "Reset"];
    let mut fixture = dialog_fixture(
        &open,
        |dialog| {
            dialog.button_place(ButtonPlace::Side).buttons([
                FooterButton::new("OK", DialogRole::Accept),
                FooterButton::new("Cancel", DialogRole::Cancel),
                FooterButton::new("Copy", DialogRole::Other),
                FooterButton::new("Reset", DialogRole::Other),
            ])
        },
        |ui| {
            for line in 0..30 {
                Text::new(format!("Line {line}")).show(ui);
            }
        },
    );
    fixture.window(SHORT_WIDE);
    fixture.settle();
    let screen = fixture.ctx().content_rect();
    for label in labels {
        let button = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect;
        assert!(screen.contains_rect(button), "{label} stays inside the short window: {button:?} in {screen:?}");
    }
    let first = |fixture: &Fixture| fixture.by_label("Line 0").map(|target| target.rect);
    let at_top = first(&fixture).expect("the first line is shown");
    assert!(screen.contains_rect(at_top), "the body keeps room for its first line: {at_top:?} in {screen:?}");
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: WHEEL_DOWN,
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    };
    fixture.frame(vec![egui::Event::PointerMoved(at_top.center()), wheel]).settle();
    assert_ne!(first(&fixture), Some(at_top), "the wheel scrolled the body");
    for label in labels {
        let button = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect;
        assert!(screen.contains_rect(button), "{label} stays in view while the body scrolls: {button:?} in {screen:?}");
    }
}

/// Cancel and a footer checkbox keep keyboard focus when side buttons change between a column and a row.
#[trial]
fn side_buttons_keep_focus_when_the_window_height_changes() {
    for leading in [false, true] {
        let open = Rc::new(Cell::new(true));
        let mut fixture = dialog_fixture(
            &open,
            move |dialog| {
                let dialog = dialog.button_place(ButtonPlace::Side).buttons([
                    FooterButton::new("OK", DialogRole::Accept),
                    FooterButton::new("Cancel", DialogRole::Cancel),
                    FooterButton::new("Copy", DialogRole::Other),
                    FooterButton::new("Reset", DialogRole::Other),
                ]);
                if leading {
                    dialog.footer(move |ui, _| {
                        Checkbox::new(Bind::given(true)).label("Preview").show(ui);
                    })
                } else {
                    dialog
                }
            },
            |ui| {
                for line in 0..30 {
                    Text::new(format!("Line {line}")).show(ui);
                }
            },
        );
        fixture.window(TALL_WIDE).settle();
        let cancel = fixture.by_label("Cancel").expect("Cancel is shown");
        let ok = fixture.by_label("OK").expect("OK is shown").rect;
        assert!(same_column(ok, cancel.rect), "the buttons start in a column");
        for _ in 0..8 {
            if crate::testing::access::focused_key(fixture.tree()) == cancel.node {
                break;
            }
            fixture.key(Key::Tab, Modifiers::NONE).settle();
        }
        assert_eq!(crate::testing::access::focused_key(fixture.tree()), cancel.node, "Tab focuses Cancel");
        let focused = fixture.focused_stop().expect("Cancel holds focus");
        fixture.window(SHORT_WIDE).settle();
        let cancel = fixture.by_label("Cancel").expect("Cancel is shown in the row");
        let ok = fixture.by_label("OK").expect("OK is shown in the row").rect;
        assert!(!same_column(ok, cancel.rect), "the buttons move into a row");
        assert_eq!(fixture.focused_stop(), Some(focused), "Cancel keeps its focus after reflow");
        assert_eq!(crate::testing::access::focused_key(fixture.tree()), cancel.node, "Cancel remains the focused button");
        fixture.window(TALL_WIDE).settle();
        let cancel = fixture.by_label("Cancel").expect("Cancel is shown in the column");
        let ok = fixture.by_label("OK").expect("OK is shown in the column").rect;
        assert!(same_column(ok, cancel.rect), "the buttons return to a column");
        assert_eq!(fixture.focused_stop(), Some(focused), "Cancel keeps its focus when the column returns");
        if leading {
            let checkbox = fixture.by_label("Preview").expect("Preview is shown");
            for _ in 0..8 {
                if crate::testing::access::focused_key(fixture.tree()) == checkbox.node {
                    break;
                }
                fixture.key(Key::Tab, Modifiers::NONE).settle();
            }
            assert_eq!(crate::testing::access::focused_key(fixture.tree()), checkbox.node, "Tab focuses Preview");
            let focused = fixture.focused_stop().expect("Preview holds focus");
            for height in [TALL_HEIGHT, SHORT_HEIGHT, TALL_HEIGHT] {
                fixture.window(Vec2::new(WIDE, height)).settle();
                assert!(fixture.by_label("Preview").is_some(), "Preview stays shown");
                assert_eq!(fixture.focused_stop(), Some(focused), "Preview keeps its focus after reflow");
                let ok = fixture.by_label("OK").expect("OK stays shown").rect;
                let cancel = fixture.by_label("Cancel").expect("Cancel stays shown").rect;
                assert_eq!(same_column(ok, cancel), height > SHORT_HEIGHT, "the buttons reflow with the window height");
            }
        }
    }
}

/// A window too short for the column of side buttons and too narrow for them in a row: the buttons keep their
/// column, so none of them runs past the window's side.
#[trial]
fn side_buttons_keep_their_column_when_a_row_is_wider_than_the_window() {
    let open = std::rc::Rc::new(Cell::new(true));
    let labels = ["OK", "Cancel", "Copy", "Reset"];
    let mut fixture = dialog_fixture(
        &open,
        |dialog| {
            dialog.button_place(ButtonPlace::Side).buttons([
                FooterButton::new("OK", DialogRole::Accept),
                FooterButton::new("Cancel", DialogRole::Cancel),
                FooterButton::new("Copy", DialogRole::Other),
                FooterButton::new("Reset", DialogRole::Other),
            ])
        },
        |ui| {
            for line in 0..30 {
                Text::new(format!("Line {line}")).show(ui);
            }
        },
    );
    fixture.settle();
    let dialog = |fixture: &Fixture| fixture.by_role(Role::DIALOG).first().expect("the dialog is shown").rect;
    let ok = fixture.by_label("OK").expect("OK is shown").rect;
    let width = dialog(&fixture).width();
    // Four buttons in a row are wider than the dialog's column of them and the body's lines together.
    fixture.window(Vec2::new(width + PAST_THE_DIALOG, SHORT_HEIGHT));
    fixture.settle();
    let shown = dialog(&fixture);
    assert!(shown.width() <= width + HALF_POINT, "the dialog is no wider than in a tall window: {shown:?} {width}");
    let rects: Vec<Rect> = labels.iter().map(|label| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect).collect();
    for (label, button) in labels.iter().zip(&rects) {
        assert!(button.max.x <= shown.max.x + HALF_POINT, "{label} stays inside the dialog's side: {button:?} in {shown:?}");
    }
    assert!(rects.windows(2).all(|pair| pair[1].min.y >= pair[0].max.y - HALF_POINT), "the buttons keep their column: {rects:?}");
    assert!((rects[0].width() - ok.width()).abs() <= HALF_POINT, "OK keeps its column width: {:?} {ok:?}", rects[0]);
}

/// A paragraph wraps in the width beside a row of side buttons in a short window.
#[trial]
fn side_buttons_leave_a_wrapping_paragraph_its_remaining_width() {
    let open = Rc::new(Cell::new(true));
    let paragraph = "The document has changes from an earlier run that were saved automatically five minutes ago.";
    let mut fixture = dialog_fixture(
        &open,
        |dialog| {
            dialog.button_place(ButtonPlace::Side).buttons([
                FooterButton::new("OK", DialogRole::Accept),
                FooterButton::new("Cancel", DialogRole::Cancel),
                FooterButton::new("Copy", DialogRole::Other),
                FooterButton::new("Reset", DialogRole::Other),
            ])
        },
        move |ui| {
            Text::new(paragraph).show(ui);
        },
    );
    fixture.window(PARAGRAPH_ROOM).settle();
    let ok = fixture.by_label("OK").expect("OK is shown").rect;
    let cancel = fixture.by_label("Cancel").expect("Cancel is shown").rect;
    assert!(!same_column(ok, cancel), "the buttons fit in a row beside the paragraph");
    let text = fixture.by_label(paragraph).expect("the paragraph is shown").rect;
    assert!(text.max.x <= ok.min.x, "the paragraph wraps beside the buttons: {text:?} {ok:?}");
    for label in ["OK", "Cancel", "Copy", "Reset"] {
        let button = fixture.by_label(label).expect("the button is shown").rect;
        assert!(fixture.ctx().content_rect().contains_rect(button), "the button stays in the window: {label} {button:?}");
    }
}

/// Custom footer controls stay in a column below side buttons that reflow into a row.
#[trial]
fn side_button_rows_keep_two_footer_checkboxes_stacked() {
    let open = Rc::new(Cell::new(true));
    let mut fixture = dialog_fixture(
        &open,
        |dialog| {
            dialog
                .button_place(ButtonPlace::Side)
                .buttons([
                    FooterButton::new("OK", DialogRole::Accept),
                    FooterButton::new("Cancel", DialogRole::Cancel),
                    FooterButton::new("Copy", DialogRole::Other),
                    FooterButton::new("Reset", DialogRole::Other),
                ])
                .footer(|ui, _| {
                    Checkbox::new(Bind::given(true)).label("Preview").show(ui);
                    Checkbox::new(Bind::given(false)).label("Remember").show(ui);
                })
        },
        |ui| {
            Text::new("Body").show(ui);
        },
    );
    fixture.window(TWO_CHECKS_ROOM).settle();
    let ok = fixture.by_label("OK").expect("OK is shown").rect;
    let cancel = fixture.by_label("Cancel").expect("Cancel is shown").rect;
    assert!(!same_column(ok, cancel), "the buttons reflow into a row");
    let preview = fixture.by_label("Preview").expect("Preview is shown").rect;
    let remember = fixture.by_label("Remember").expect("Remember is shown").rect;
    assert!(preview.min.y >= ok.max.y, "the controls stay below the buttons");
    assert!(aligned_left(preview, remember) && remember.min.y >= preview.max.y, "the controls stay stacked: {preview:?} {remember:?}");
}

/// A rejected side-button row is not measured again while its room and content stay the same.
#[trial]
fn side_buttons_reuse_a_rejected_row_fit() {
    let open = Rc::new(Cell::new(true));
    let rows = Rc::new(Cell::new(0));
    let counted = Rc::clone(&rows);
    let mut fixture = dialog_fixture(
        &open,
        move |dialog| {
            let counted = Rc::clone(&counted);
            dialog
                .button_place(ButtonPlace::Side)
                .buttons([
                    FooterButton::new("OK", DialogRole::Accept),
                    FooterButton::new("Cancel", DialogRole::Cancel),
                    FooterButton::new("Copy", DialogRole::Other),
                    FooterButton::new("Reset", DialogRole::Other),
                ])
                .settle_buttons(move |cx, _| {
                    if cx.footer_across() {
                        counted.set(counted.get() + 1);
                    }
                })
        },
        |ui| {
            Text::new("Body").show(ui);
        },
    );
    fixture.window(NARROW_ROOM).settle();
    assert!(rows.get() > 0, "the row was tried before it was rejected");
    rows.set(0);
    fixture.frame(Vec::new());
    assert_eq!(rows.get(), 0, "the unchanged rejected row is not measured again");
    let ok = fixture.by_label("OK").expect("OK is shown").rect;
    let cancel = fixture.by_label("Cancel").expect("Cancel is shown").rect;
    assert!(same_column(ok, cancel), "the buttons keep their column");
}

/// Shorter labels retry a rejected row even when the widest button keeps its width.
#[trial]
fn side_buttons_retry_a_rejected_row_when_other_labels_shorten() {
    let open = Rc::new(Cell::new(true));
    let short = Rc::new(Cell::new(false));
    let changed = Rc::clone(&short);
    let longest = "Keep this longest button label unchanged";
    let mut fixture = dialog_fixture(
        &open,
        move |dialog| {
            let labels = if changed.get() {
                ["Cancel", "Copy", "Reset"]
            } else {
                ["Cancel the current operation", "Copy the current document", "Reset the current options"]
            };
            dialog.button_place(ButtonPlace::Side).buttons([
                FooterButton::new(longest, DialogRole::Accept),
                FooterButton::new(labels[0], DialogRole::Cancel),
                FooterButton::new(labels[1], DialogRole::Other),
                FooterButton::new(labels[2], DialogRole::Other),
            ])
        },
        |ui| {
            Text::new("The document has changes from an earlier run that were saved automatically five minutes ago.").show(ui);
        },
    );
    fixture.window(MEDIUM_ROOM).settle();
    let before = fixture.by_label(longest).expect("the longest button is shown").rect;
    let cancel = fixture.by_label("Cancel the current operation").expect("Cancel is shown").rect;
    assert!(same_column(before, cancel), "the long labels keep their column");
    short.set(true);
    fixture.settle();
    let after = fixture.by_label(longest).expect("the longest button stays shown").rect;
    let cancel = fixture.by_label("Cancel").expect("the shorter Cancel is shown").rect;
    assert!(!same_column(after, cancel), "the shorter labels allow the row");
    assert!((before.width() - after.width()).abs() <= HALF_POINT, "the widest button keeps its width: {before:?} {after:?}");
    for label in [longest, "Cancel", "Copy", "Reset"] {
        let button = fixture.by_label(label).expect("the button is shown").rect;
        assert!(fixture.ctx().content_rect().contains_rect(button), "the button stays in the window: {label} {button:?}");
    }
}

/// Whether four side buttons labeled `labels` stand in a row in a dialog in a window `width` wide and 140 high, and
/// their widths there.
fn side_row_at(width: f32, labels: [&'static str; 4]) -> (bool, Vec<f32>) {
    let open = Rc::new(Cell::new(true));
    let mut fixture = dialog_fixture(
        &open,
        move |dialog| {
            dialog.button_place(ButtonPlace::Side).buttons([
                FooterButton::new(labels[0], DialogRole::Accept),
                FooterButton::new(labels[1], DialogRole::Cancel),
                FooterButton::new(labels[2], DialogRole::Other),
                FooterButton::new(labels[3], DialogRole::Other),
            ])
        },
        |ui| {
            Text::new("Body").show(ui);
        },
    );
    fixture.rounded_theme().window(Vec2::new(width, SHORT_HEIGHT)).settle();
    let rects: Vec<Rect> = labels.iter().map(|label| fixture.by_label(label).expect("the button is shown").rect).collect();
    (!same_column(rects[0], rects[1]), rects.iter().map(Rect::width).collect())
}

/// Shorter labels retry a rejected row when the column's least button width hides the change.
#[trial]
fn side_buttons_retry_a_rejected_row_when_the_column_hides_shorter_labels() {
    const LONG: [&str; 4] = ["Duplicates", "Translated", "Calibrated", "Rearranges"];
    const SHORT: [&str; 4] = ["A", "B", "C", "D"];
    let Some(row) = (200..1200).step_by(4).map(|width| width as f32).find(|width| side_row_at(*width, LONG).0) else {
        panic!("the long labels stand in a row in a wide window");
    };
    let (_, widths) = side_row_at(row, LONG);
    let (_, short) = side_row_at(1200.0, SHORT);
    let saved: f32 = widths.iter().zip(&short).map(|(long, short)| long - short).sum();
    assert!(saved >= SHORTER_ROW, "the shorter labels make the row narrower: {widths:?} {short:?}");
    let width = row - 4.0;
    let shorter = Rc::new(Cell::new(false));
    let changed = Rc::clone(&shorter);
    let open = Rc::new(Cell::new(true));
    let mut fixture = dialog_fixture(
        &open,
        move |dialog| {
            let labels = if changed.get() { SHORT } else { LONG };
            dialog.button_place(ButtonPlace::Side).buttons([
                FooterButton::new(labels[0], DialogRole::Accept),
                FooterButton::new(labels[1], DialogRole::Cancel),
                FooterButton::new(labels[2], DialogRole::Other),
                FooterButton::new(labels[3], DialogRole::Other),
            ])
        },
        |ui| {
            Text::new("Body").show(ui);
        },
    );
    fixture.rounded_theme().window(Vec2::new(width, SHORT_HEIGHT)).settle();
    let first = fixture.by_label(LONG[0]).expect("the first button is shown").rect;
    let second = fixture.by_label(LONG[1]).expect("the second button is shown").rect;
    assert!(same_column(first, second), "the long labels keep their column");
    let column: Vec<f32> = LONG.iter().map(|label| fixture.by_label(label).expect("the button is shown").rect.width()).collect();
    let (row, short_column) = side_row_at(200.0, SHORT);
    assert!(!row, "the short labels keep a column in a narrow window");
    let hidden = column.iter().zip(&short_column).all(|(long, short)| (long - short).abs() <= 0.5);
    assert!(hidden, "the column's least width hides the labels: {column:?} {short_column:?}");
    shorter.set(true);
    fixture.settle();
    let first = fixture.by_label(SHORT[0]).expect("the first button is shown").rect;
    let second = fixture.by_label(SHORT[1]).expect("the second button is shown").rect;
    assert!(!same_column(first, second), "the shorter labels allow the row: column widths {column:?}");
}

/// Labels that `settle_buttons` shortens retry a rejected row, as labels the dialog is given do.
#[trial]
fn side_buttons_retry_a_rejected_row_when_settled_labels_shorten() {
    const LONG: [&str; 4] = ["Duplicates", "Translated", "Calibrated", "Rearranges"];
    const SHORT: [&str; 4] = ["A", "B", "C", "D"];
    let Some(row) = (200..1200).step_by(4).map(|width| width as f32).find(|width| side_row_at(*width, LONG).0) else {
        panic!("the long labels stand in a row in a wide window");
    };
    let shorter = Rc::new(Cell::new(false));
    let changed = Rc::clone(&shorter);
    let open = Rc::new(Cell::new(true));
    let mut fixture = dialog_fixture(
        &open,
        move |dialog| {
            let changed = Rc::clone(&changed);
            dialog
                .button_place(ButtonPlace::Side)
                .buttons([
                    FooterButton::new(LONG[0], DialogRole::Accept),
                    FooterButton::new(LONG[1], DialogRole::Cancel),
                    FooterButton::new(LONG[2], DialogRole::Other),
                    FooterButton::new(LONG[3], DialogRole::Other),
                ])
                .settle_buttons(move |_, buttons| {
                    if changed.get() {
                        for (button, label) in buttons.iter_mut().zip(SHORT) {
                            *button = FooterButton::new(label, button.role());
                        }
                    }
                })
        },
        |ui| {
            Text::new("Body").show(ui);
        },
    );
    fixture.rounded_theme().window(Vec2::new(row - 4.0, SHORT_HEIGHT)).settle();
    let first = fixture.by_label(LONG[0]).expect("the first button is shown").rect;
    let second = fixture.by_label(LONG[1]).expect("the second button is shown").rect;
    assert!(same_column(first, second), "the long labels keep their column");
    shorter.set(true);
    fixture.settle();
    let first = fixture.by_label(SHORT[0]).expect("the first button is shown").rect;
    let second = fixture.by_label(SHORT[1]).expect("the second button is shown").rect;
    assert!(!same_column(first, second), "the settled shorter labels allow the row");
}

/// The painted frames of the buttons labeled `label`, each with the part of the window it can be seen in: for each
/// painted label, the smallest rect shape around its text, and the clip that shape paints under within the window.
fn button_frames(fixture: &mut Fixture, label: &str) -> Vec<(Rect, Rect)> {
    let screen = fixture.ctx().content_rect();
    let shapes = fixture.frame_clipped_shapes();
    let texts = shapes.iter().filter_map(|(_, shape)| match shape {
        egui::Shape::Text(text) if text.galley.text() == label => Some(shape.visual_bounding_rect()),
        _ => None,
    });
    texts
        .filter_map(|text| {
            let around = shapes.iter().filter_map(|(clip, shape)| match shape {
                egui::Shape::Rect(frame) if frame.rect.contains_rect(text) => Some((frame.rect, clip.intersect(screen))),
                _ => None,
            });
            around.min_by(|(a, _), (b, _)| a.area().total_cmp(&b.area()))
        })
        .collect()
}

/// A button at the end of a tall body scrolls with the body: its whole frame, not only its label, is out of view
/// until the body is scrolled to its end, and then in view.
#[trial]
fn a_button_at_the_end_of_a_tall_body_comes_wholly_into_view_at_the_end_of_the_scroll() {
    let open = std::rc::Rc::new(Cell::new(true));
    let mut fixture = dialog_fixture(
        &open,
        |dialog| dialog.buttons([FooterButton::new("OK", DialogRole::Accept)]),
        |ui| {
            for line in 0..60 {
                Text::new(format!("Line {line}")).show(ui);
            }
            Button::new("Stop").show(ui);
        },
    );
    fixture.room(SHORT_ROOM);
    fixture.settle();
    let before = button_frames(&mut fixture, "Stop");
    assert!(before.iter().all(|(frame, view)| !view.intersects(*frame)), "the button is out of view before the body scrolls: {before:?}");

    let over = fixture.by_role(Role::DIALOG).into_iter().next().expect("the dialog is shown").rect.center();
    for _ in 0..10 {
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: WHEEL_DOWN,
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        };
        fixture.frame(vec![egui::Event::PointerMoved(over), wheel]).settle();
    }
    let after = button_frames(&mut fixture, "Stop");
    assert!(!after.is_empty(), "the button's frame is painted once the body is scrolled to its end");
    assert!(after.iter().all(|(frame, view)| view.contains_rect(*frame)), "the button's whole frame is in view at the end of the scroll: {after:?}");
}

#[trial]
fn an_armed_answer_waits_until_its_prompt_was_seen() {
    let open = std::rc::Rc::new(Cell::new(true));
    let closed = std::rc::Rc::new(Cell::new(None));
    let (shown, seen) = (std::rc::Rc::clone(&open), std::rc::Rc::clone(&closed));
    let mut fixture = Fixture::new(move |ui| {
        let mut now = shown.get();
        if now {
            let out = Dialog::new("Options")
                .opened(Bind::bound(&mut now))
                .buttons([FooterButton::new("Delete", DialogRole::Destructive).armed_after(1.0), FooterButton::new("Cancel", DialogRole::Cancel)])
                .show(ui, |_, _| {});
            if out.output.closed.is_some() {
                seen.set(out.output.closed);
            }
        }
        shown.set(now);
    });
    // The wait counts while the window has the focus, which the fixture's window has once it reports it.
    fixture.frame(vec![egui::Event::WindowFocused(true)]);
    fixture.settle();
    let press = |fixture: &mut Fixture| {
        let delete = fixture.by_label("Delete").expect("the armed button is shown");
        fixture.click(&delete).idle(2);
    };
    press(&mut fixture);
    assert_eq!(closed.get(), None, "a click before the delay does nothing");
    fixture.key(Key::Enter, Modifiers::NONE).idle(2);
    assert_eq!(closed.get(), None, "nor does Enter");

    open.set(false);
    fixture.idle(2);
    open.set(true);
    fixture.idle(40);
    press(&mut fixture);
    assert_eq!(closed.get(), None, "a frame without the prompt restarted the wait");

    fixture.idle(90);
    press(&mut fixture);
    assert_eq!(closed.get(), Some(CloseReason::Activated), "after the delay the answer takes the click");
}

#[trial]
fn escape_on_a_prompt_without_cancel_answers_cancel() {
    let prompt = || {
        StandardPrompt::custom("Continue?")
            .button(PromptChoice::Proceed, "Continue")
            .button(PromptChoice::Alternate, "Other")
            .alternate_role(DialogRole::Alternative)
    };
    assert_eq!(prompt_answer_to(prompt(), Key::Escape), Some(PromptChoice::Cancel));
    assert_eq!(prompt_answer_to(link_prompt(), Key::Escape), Some(PromptChoice::Cancel));
    let (host, mut fixture) = hosted(prompt());
    let close = fixture.by_label("Close").expect("close action");
    fixture.click(&close).idle(2);
    assert!(
        matches!(host.borrow_mut().take::<StandardPrompt>(), Some(DialogResult::Ok(answer)) if answer.choice == PromptChoice::Cancel && !answer.skip)
    );
}

#[trial]
fn a_prompts_footer_buttons_answer_to_its_key() {
    let prompt = || {
        StandardPrompt::custom("Continue?")
            .button(PromptChoice::Proceed, "Continue")
            .button(PromptChoice::Alternate, "Other")
            .button(PromptChoice::Cancel, "Cancel")
            .automation_key("question")
    };
    for (part, expected) in [("ok", PromptChoice::Proceed), ("cancel", PromptChoice::Cancel), ("alternate", PromptChoice::Alternate)] {
        let (host, mut fixture) = hosted(prompt());
        let key = format!("question.{part}");
        let node = fixture.tree().keys().into_iter().find(|node| fixture.tree().key_of(*node) == Some(key.as_str())).expect("keyed footer button");
        let target = fixture.target(node).expect("footer button has bounds");
        fixture.click(&target).idle(2);
        assert!(
            matches!(host.borrow_mut().take::<StandardPrompt>(), Some(DialogResult::Ok(answer)) if answer.choice == expected),
            "{key} answers {expected:?}"
        );
    }
    let (_, fixture) = hosted(StandardPrompt::custom("Continue?").button(PromptChoice::Proceed, "Continue"));
    assert!(fixture.tree().keys().into_iter().all(|node| fixture.tree().key_of(node).is_none()), "an unkeyed prompt gives its buttons no keys");
}

#[trial]
fn a_blocked_save_gives_no_save_answer_and_refuses_the_script_choice() {
    let (host, fixture) =
        hosted(HostedUnsavedChangesDialog::new(UnsavedChangesDialog::new(CloseScope::Close, "poster").save_blocked(Some("Unavailable".into()))));
    let save = fixture.by_label("Save").or_else(|| fixture.by_label("Yes")).expect("Save is shown");
    assert!(fixture.tree().is_disabled_key(save.node));
    let mut host = host.borrow_mut();
    let dialog = host.get_mut::<HostedUnsavedChangesDialog>().expect("open dialog");
    let ctx = fixture.ctx();
    assert!(dialog.confirm(ctx).is_none());
    let value = serde_json::json!("save");
    assert_eq!(dialog.set_json_field(ctx, "choice", value.clone()), Err(super::FieldRefusal::Rejects(&value).message("choice")));
    assert!(dialog.json_fields().is_some_and(|fields| fields["saveBlocked"] == "Unavailable"));
    dialog.set_save_blocked(None);
    assert!(dialog.set_json_field(ctx, "choice", serde_json::json!("save")).is_ok());
    assert!(dialog.confirm(ctx).is_some_and(|answer| answer.answer == CloseAnswer::Save));
}

#[trial]
fn a_recovery_offer_shows_its_note_and_location_and_escape_answers_nothing() {
    let document = || RecoveredDocument::new("poster", "poster", Duration::from_secs(30)).note("Session ended").location("Recovery folder");
    let (host, mut fixture) = hosted(RecoveryDialog::new(document()));
    assert!(fixture.by_label("Session ended").is_some());
    assert!(fixture.by_label("Recovery folder").is_some());
    fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    assert!(matches!(host.borrow_mut().take::<RecoveryDialog>(), Some(DialogResult::Cancel)));
    let (host, mut fixture) = hosted(RecoveryDialog::new(document()));
    let close = fixture.by_label("Close").expect("close action");
    fixture.click(&close).idle(2);
    assert!(matches!(host.borrow_mut().take::<RecoveryDialog>(), Some(DialogResult::Cancel)));
    let (host, mut fixture) = hosted(RecoveryDialog::new(document()).remaining(2));
    {
        let mut host = host.borrow_mut();
        let dialog = host.get_mut::<RecoveryDialog>().expect("open dialog");
        assert!(dialog.set_json_field(fixture.ctx(), "applyToAll", serde_json::json!(true)).is_ok());
        assert!(dialog.confirm(fixture.ctx()).is_some_and(|answer| answer.apply_to_all));
    }
    fixture.key(Key::Enter, Modifiers::NONE).idle(2);
    assert!(
        matches!(host.borrow_mut().take::<RecoveryDialog>(), Some(DialogResult::Ok(answer)) if answer.answer == RecoveryAnswer::Recover && answer.apply_to_all)
    );
    for (label, expected) in [("Discard", RecoveryAnswer::Discard), ("Recover", RecoveryAnswer::Recover)] {
        let (host, mut fixture) = hosted(RecoveryDialog::new(document()));
        let button = fixture.by_label(label).expect("recovery answer button");
        fixture.click(&button).idle(2);
        assert!(matches!(host.borrow_mut().take::<RecoveryDialog>(), Some(DialogResult::Ok(answer)) if answer.answer == expected));
    }
}

#[trial]
fn the_session_list_answers_for_the_chosen_row_and_not_now_keeps_every_copy() {
    let dialog = || {
        let documents = ["first", "second"].map(|key| RecoveredDocument::new(key, key, Duration::from_secs(30)));
        RecoveryDialog::sessions(documents).expect("documents to offer")
    };
    assert!(RecoveryDialog::sessions([]).is_none());
    let (host, mut fixture) = hosted(dialog());
    let later = fixture.by_label("Not Now").expect("Not Now answer");
    fixture.click(&later).idle(2);
    assert!(matches!(host.borrow_mut().take::<RecoveryDialog>(), Some(DialogResult::Cancel)));
    for (label, expected) in [("Discard", RecoveryAnswer::Discard), ("Recover", RecoveryAnswer::Recover)] {
        let (host, mut fixture) = hosted(dialog());
        let rows = fixture.by_role(Role::RADIO_BUTTON);
        assert_eq!(rows.len(), 2, "one row per session");
        fixture.click(&rows[1]).idle(2);
        assert!(host.borrow_mut().get_mut::<RecoveryDialog>().is_some_and(|dialog| dialog.document().key == "second"));
        let button = fixture.by_label(label).expect("recovery answer button");
        fixture.click(&button).idle(2);
        let taken = host.borrow_mut().take::<RecoveryDialog>();
        assert!(matches!(taken, Some(DialogResult::Ok(answer)) if answer.answer == expected && answer.document == 1 && !answer.apply_to_all));
    }
    let (host, fixture) = hosted(RecoveryDialog::sessions([RecoveredDocument::new("only", "only", Duration::from_secs(30))]).expect("a document"));
    assert!(fixture.by_role(Role::RADIO_BUTTON).is_empty(), "a single session lists no rows");
    let mut host = host.borrow_mut();
    let dialog = host.get_mut::<RecoveryDialog>().expect("open dialog");
    assert!(dialog.set_json_field(fixture.ctx(), "document", serde_json::json!("missing")).is_err());
}

/// Shown without a host, the session list keeps the chosen row across passes itself, so Recover answers for it.
#[trial]
fn an_unhosted_session_list_keeps_the_chosen_row_until_the_answer() {
    let answered = Rc::new(RefCell::new(None));
    let seen = Rc::clone(&answered);
    let mut fixture = Fixture::new(move |ui| {
        let documents = ["first", "second"].map(|key| RecoveredDocument::new(key, key, Duration::from_secs(30)));
        let shown = RecoveryDialog::sessions(documents).expect("documents to offer").show(ui);
        if let Some(choice) = shown.answer {
            *seen.borrow_mut() = Some(choice);
        }
    });
    fixture.settle();
    let rows = fixture.by_role(Role::RADIO_BUTTON);
    assert_eq!(rows.len(), 2, "one row per session");
    fixture.click(&rows[1]).idle(2);
    let recover = fixture.by_label("Recover").expect("Recover answer");
    fixture.click(&recover).idle(2);
    let choice = answered.borrow_mut().take().expect("Recover answers");
    assert!(choice.answer == RecoveryAnswer::Recover && choice.document == 1, "the answer is for the chosen row");
}

#[trial]
fn unsaved_dialog_exposes_its_stable_automation_key() {
    let mut fixture = Fixture::new(|ui| {
        UnsavedChangesDialog::new(CloseScope::Close, "Document").automation_key("unsaved").show(ui);
    });
    fixture.settle();
    assert_eq!(fixture.tree().find_key("unsaved").len(), 1);
}

/// Horizontal title drag used to save a position without resizing the dialog.
const OPENING_MOVE: Vec2 = Vec2::new(20.0, 0.0);

/// A resizable dialog with no size of its own, whose content is taller than its window, opens at the share of the
/// window's height every dialog is capped at. The user may resize it past that, and it reopens at the size it was left
/// at.
#[trial]
fn a_resizable_dialog_opens_within_the_cap_of_every_dialog_and_resizes_past_it() {
    let fixture_of = |open: &Rc<Cell<bool>>, resizable: bool| {
        let mut fixture = dialog_fixture(
            open,
            move |dialog| {
                let dialog = dialog.buttons([FooterButton::new("OK", DialogRole::Accept)]);
                if resizable { dialog.resizable(true).remember(crate::contract::SaveKey::new("trial.dialog-cap")) } else { dialog }
            },
            |ui| {
                for line in 0..60 {
                    Text::new(format!("Line {line}")).show(ui);
                }
            },
        );
        fixture.window(TALL_WIDE).settle();
        fixture
    };
    let dialog = |fixture: &Fixture| fixture.by_role(Role::DIALOG).into_iter().next().expect("the dialog is shown").rect;
    let plain = dialog(&fixture_of(&Rc::new(Cell::new(true)), false));
    let open = Rc::new(Cell::new(true));
    let mut fixture = fixture_of(&open, true);
    let window = fixture.ctx().content_rect();
    let opened = dialog(&fixture);
    assert!((opened.height() - plain.height()).abs() < HALF_POINT, "it opens as tall as a dialog of one size: {opened:?}, {plain:?}");
    assert!(opened.top() > window.top() && opened.bottom() < window.bottom(), "the window shows above and below it: {opened:?} in {window:?}");

    let title =
        fixture.by_role(Role::HEADING).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Options")).expect("the title band");
    fixture.drag(&title, OPENING_MOVE).settle();
    reopen(&mut fixture, &open);
    let moved = dialog(&fixture);
    assert!((moved.height() - opened.height()).abs() < HALF_POINT, "a saved position alone keeps the cap: {opened:?} -> {moved:?}");
    assert!(moved.left() > opened.left(), "the saved move took effect: {opened:?} -> {moved:?}");

    fixture.drag_at(moved.center_bottom() - Vec2::new(0.0, 1.0), PAST_THE_EDGE).settle();
    let resized = dialog(&fixture);
    assert!(resized.height() > opened.height() + HALF_POINT, "its bottom edge resizes it past the cap: {opened:?} -> {resized:?}");
    reopen(&mut fixture, &open);
    assert_eq!(dialog(&fixture), resized, "it reopens at the size the user left it at");
}

/// Caller positions set through either public path bypass the opening cap. Returning to a centered placement
/// restores the cap, regardless of which path previously supplied a position.
#[trial]
fn a_resizable_dialog_its_caller_places_opens_from_its_content() {
    let dialog_of = |placement: u8| {
        let open = Rc::new(Cell::new(true));
        let mut fixture = dialog_fixture(
            &open,
            move |dialog| {
                let dialog = dialog.buttons([FooterButton::new("OK", DialogRole::Accept)]).resizable(true);
                let pos = Pos2::new(10.0, 10.0);
                match placement {
                    1 => dialog.first_place(pos, egui::Align2::LEFT_TOP),
                    2 => dialog.overlay(|mut overlay| {
                        overlay.place = crate::contract::overlay::Place::Float(crate::contract::overlay::FloatPlace::at(pos));
                        overlay
                    }),
                    3 => dialog.first_place(pos, egui::Align2::LEFT_TOP).overlay(|mut overlay| {
                        overlay.place = crate::contract::overlay::Place::Float(crate::contract::overlay::FloatPlace::centred());
                        overlay
                    }),
                    _ => dialog,
                }
            },
            |ui| {
                for line in 0..60 {
                    Text::new(format!("Line {line}")).show(ui);
                }
            },
        );
        fixture.window(TALL_WIDE).settle();
        fixture.by_role(Role::DIALOG).into_iter().next().expect("the dialog is shown").rect
    };
    let centered = dialog_of(0);
    for placement in [1, 2] {
        let placed = dialog_of(placement);
        assert!(placed.height() > centered.height() + HALF_POINT, "placement {placement} opens taller than a centered one: {placed:?}, {centered:?}");
    }
    let reset = dialog_of(3);
    assert!((reset.height() - centered.height()).abs() < HALF_POINT, "centering restores the cap: {reset:?}, {centered:?}");
}

/// The default size of the dialog in the trial below.
const OPTIONS_SIZE: Vec2 = Vec2::new(700.0, 400.0);

/// photocraft#18850: a resizable dialog with a default size, shown by an app whose panels already took the window's
/// height (its flow has no room left), stands its side buttons in one column in a window tall enough for them. Its
/// measuring run took the room from that flow, 0 high, and stood the buttons in a row.
#[trial]
fn a_sized_dialog_shown_after_the_apps_panels_keeps_its_side_buttons_in_a_column() {
    let open = std::rc::Rc::new(Cell::new(true));
    let shown = std::rc::Rc::clone(&open);
    let mut fixture = Fixture::new(move |ui| {
        // The app's panels take the whole height first.
        Stack::new().fill().show(ui, |_, _| {});
        let mut now = shown.get();
        if now {
            Dialog::new("Options")
                .opened(Bind::bound(&mut now))
                .resizable(true)
                .overlay(|overlay| overlay.size(OPTIONS_SIZE))
                .button_place(ButtonPlace::Side)
                .buttons([
                    FooterButton::new("OK", DialogRole::Accept),
                    FooterButton::new("Cancel", DialogRole::Cancel),
                    FooterButton::new("Prev", DialogRole::Other),
                    FooterButton::new("Next", DialogRole::Other),
                ])
                .show(ui, |ui, _| {
                    for line in 0..30 {
                        Text::new(format!("Line {line}")).show(ui);
                    }
                });
        }
        shown.set(now);
    });
    fixture.window(TALL_WIDE);
    fixture.settle();
    let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect;
    let (ok, cancel, prev, next) = (rect("OK"), rect("Cancel"), rect("Prev"), rect("Next"));
    assert!(
        ok.max.y <= cancel.min.y && cancel.max.y <= prev.min.y && prev.max.y <= next.min.y,
        "OK, Cancel, Prev, Next top to bottom: {ok:?} {cancel:?} {prev:?} {next:?}"
    );
    for button in [cancel, prev, next] {
        assert!(same_column(ok, button), "one column, one width: {ok:?} {button:?}");
    }
}
