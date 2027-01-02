//! The dialog host and stack.

use craft_behavior::{Metrics, MotionMode, PartKey, Sense};
use craft_host::target::{Os, WindowChrome};
use craft_theme::variant::Tone;
use craft_ui::buttons::Button;
use craft_ui::contract::overlay::{Dismiss, OpenFilter, Outside, OverlayFit, UnfocusedEscape, any_open};
use craft_ui::contract::{Bind, Common, Component, Cx, MeasureCx, PartsCx, Props as _, Role, Show as _, ShowContainer as _};
use craft_ui::dialog::stories::hosted;
use craft_ui::dialog::{
    Alert, ChildDialog, CloseAnswer, CloseScope, Dialog, DialogHost, DialogId, DialogPlacement, DialogResult, DialogStack, HoldsOk, HostedAlert,
    HostedUnsavedChangesDialog, JobAnswer, JobProgress, Prompt, PromptChoice, PromptKind, RecoveredDocument, RecoveryAnswer, RecoveryChoice,
    RecoveryDialog, StackDialog, StandardPrompt, StartupStage, UnsavedChangesDialog, dialog_id,
};
use craft_ui::display::{IconExtent, Text};
use craft_ui::notices::{Notice, NoticeLayout};
use craft_ui::popover::Popover;
use craft_ui::runtime::commands::{self, CommandSet as _, CommandState, Commands as _, EditCommands, FireSource, WindowCommand};
use craft_ui::runtime::env::{Direction, Label};
use craft_ui::runtime::frame::take_output;
use craft_ui::runtime::windows::{WindowHit, WindowHost};
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::style::{ComponentStyle, StyleCx};
use craft_ui::testing::{Fixture, Frames, Story, StoryData, StoryOutput, pointer, trial};
use craft_ui::text::TextField;
use egui::{Key, Modifiers, Pos2, Rect, Response, Ui, Vec2, ViewportId, vec2};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// A dialog with no content: it records whether it was the top of the stack when shown and finishes with
/// `finish` once set.
struct Probe<const N: usize> {
    key: &'static str,
    instance: Option<DialogId>,
    top: bool,
    finish: Option<DialogResult<u32>>,
    shows: usize,
}

impl<const N: usize> Probe<N> {
    fn new(key: &'static str) -> Self {
        Self { key, instance: None, top: false, finish: None, shows: 0 }
    }
}

impl<const N: usize> StackDialog for Probe<N> {
    type Result = u32;

    fn id(&self) -> DialogId {
        dialog_id(self.key)
    }

    fn instance(&self) -> Option<DialogId> {
        self.instance
    }

    fn show(&mut self, _: &mut Ui, stack: &DialogStack) -> Option<DialogResult<u32>> {
        self.top = stack.is_top(StackDialog::id(self));
        self.shows += 1;
        self.finish.take()
    }

    fn confirm(&mut self, _: &egui::Context) -> Option<u32> {
        Some(N as u32)
    }
}

fn run(host: &mut DialogHost, frames: &mut Frames) {
    frames.frame(Vec::new(), |ui| host.run(ui));
}

/// A fixture that runs `host` each pass.
fn running(host: &Rc<RefCell<DialogHost>>) -> Fixture {
    let shown = Rc::clone(host);
    Fixture::new(move |ui| shown.borrow_mut().run(ui))
}

#[trial]
fn cancelling_a_parent_cancels_its_children() {
    let mut frames = Frames::new();
    let mut host = DialogHost::new();
    let parent = host.open(Probe::<1>::new("parent"));
    host.open_child(Probe::<2>::new("child"), parent);
    run(&mut host, &mut frames);

    host.get_mut::<Probe<2>>().unwrap().finish = Some(DialogResult::Cancel);
    run(&mut host, &mut frames);
    assert!(host.is_open::<Probe<1>>() && !host.is_open::<Probe<2>>());
    assert_eq!(host.take::<Probe<2>>(), Some(DialogResult::Cancel));

    host.open_child(Probe::<2>::new("child"), parent);
    assert!(host.cancel::<Probe<1>>(&frames.ctx));
    assert!(host.is_empty() && host.stack().is_empty());
    assert_eq!(host.take::<Probe<1>>(), Some(DialogResult::Cancel));
    assert_eq!(host.take::<Probe<2>>(), Some(DialogResult::Cancel));
}

/// A dialog that keeps an answer when it is canceled.
struct Kept(&'static str);

impl StackDialog for Kept {
    type Result = u32;

    fn id(&self) -> DialogId {
        dialog_id(self.0)
    }

    fn show(&mut self, _: &mut Ui, _: &DialogStack) -> Option<DialogResult<u32>> {
        None
    }

    fn answer_on_cancel(&self) -> Option<u32> {
        Some(7)
    }
}

/// A dialog with an answer for a cancel gives it whichever way the host closes it: by its type, by its id, with its
/// parent, or for another dialog of its type.
#[trial]
fn a_dialog_closed_from_outside_gives_its_answer_on_cancel() {
    let mut frames = Frames::new();
    for way in 0..4 {
        let mut host = DialogHost::new();
        let parent = host.open(Probe::<1>::new("parent"));
        let id = host.open_child(Kept("kept"), parent);
        run(&mut host, &mut frames);
        match way {
            0 => assert!(host.cancel::<Kept>(&frames.ctx)),
            1 => assert!(host.cancel_by_id(&frames.ctx, id)),
            2 => assert!(host.cancel::<Probe<1>>(&frames.ctx)),
            _ => {
                host.open(Kept("next"));
            }
        }
        assert_eq!(host.take::<Kept>(), Some(DialogResult::Ok(7)), "way {way}");
    }
}

/// OK on a dialog waits for the child open over it: the host refuses the parent's confirm until the child closes.
#[trial]
fn a_parent_with_an_open_child_refuses_confirm() {
    let mut frames = Frames::new();
    let mut host = DialogHost::new();
    let parent = host.open(Probe::<1>::new("parent"));
    let child = host.open_child(Probe::<2>::new("child"), parent);
    run(&mut host, &mut frames);
    assert!(!host.confirm_by_id(&frames.ctx, parent), "the parent's OK waits for its child");
    assert!(host.is_open::<Probe<1>>() && host.is_open::<Probe<2>>());
    assert!(host.confirm_by_id(&frames.ctx, child));
    assert!(host.confirm_by_id(&frames.ctx, parent), "with the child closed, the parent confirms");
    assert_eq!(host.take::<Probe<1>>(), Some(DialogResult::Ok(1)));
}

/// Two dialogs of different types open under one id: closing one leaves the other open, on the stack and answering
/// by the id, whether the first was cancelled, confirmed, finished in a pass or replaced by another of its type.
#[trial]
fn closing_one_of_two_dialogs_that_share_an_id_leaves_the_other_open() {
    let mut frames = Frames::new();
    for way in 0..4 {
        let mut host = DialogHost::new();
        let id = host.open(Probe::<1>::new("shared"));
        assert_eq!(host.open(Probe::<2>::new("shared")), id);
        run(&mut host, &mut frames);
        match way {
            0 => assert!(host.cancel_by_id(&frames.ctx, id)),
            1 => assert!(host.confirm_by_id(&frames.ctx, id)),
            2 => {
                host.get_mut::<Probe<1>>().unwrap().finish = Some(DialogResult::Cancel);
                run(&mut host, &mut frames);
            }
            _ => {
                host.open(Probe::<1>::new("shared"));
                assert!(host.cancel::<Probe<1>>(&frames.ctx));
            }
        }
        assert!(!host.is_open::<Probe<1>>(), "way {way}");
        assert!(host.is_open::<Probe<2>>() && host.stack().contains(id), "the other dialog stays open (way {way})");
        assert_eq!(host.take::<Probe<2>>(), None, "way {way}");
        assert!(host.cancel_by_id(&frames.ctx, id), "the other dialog still answers by the id (way {way})");
        assert!(host.is_empty() && host.stack().is_empty(), "way {way}");
        assert_eq!(host.take::<Probe<2>>(), Some(DialogResult::Cancel), "way {way}");
    }
}

/// Two dialogs of different types share an id and each reports its own parent. Canceling the parent closes its child
/// and leaves the other dialog open in either opening order, including when the child replaces a dialog of its type.
#[trial]
fn a_child_that_shares_an_id_with_another_dialog_closes_on_parent_cancel() {
    let mut frames = Frames::new();
    for way in 0..3 {
        let mut host = DialogHost::new();
        let parent = host.open(Probe::<3>::new("parent"));
        let id = dialog_id("shared");
        match way {
            0 => {
                host.open(Probe::<1>::new("shared"));
                host.open_child(Probe::<2>::new("shared"), parent);
            }
            1 => {
                host.open_child(Probe::<2>::new("shared"), parent);
                host.open(Probe::<1>::new("shared"));
            }
            _ => {
                host.open(Probe::<2>::new("shared"));
                host.open(Probe::<1>::new("shared"));
                host.open_child(Probe::<2>::new("shared"), parent);
                assert_eq!(host.take::<Probe<2>>(), Some(DialogResult::Cancel), "the replaced dialog's Cancel");
            }
        }
        run(&mut host, &mut frames);
        let parents: Vec<_> = host.open_dialogs().iter().filter(|open| open.id == id).map(|open| open.parent).collect();
        assert_eq!(parents.len(), 2, "way {way}");
        assert!(parents.contains(&None) && parents.contains(&Some(parent)), "each dialog reports its own parent (way {way})");

        assert!(host.cancel::<Probe<3>>(&frames.ctx));
        assert!(!host.is_open::<Probe<2>>(), "the child closes with its parent (way {way})");
        assert_eq!(host.take::<Probe<2>>(), Some(DialogResult::Cancel), "way {way}");
        assert!(host.is_open::<Probe<1>>() && host.stack().contains(id), "the other dialog of the id stays open (way {way})");
        assert!(!host.stack().has_child(parent), "way {way}");
        assert!(host.cancel_by_id(&frames.ctx, id), "way {way}");
        assert!(host.is_empty() && host.stack().is_empty(), "way {way}");
    }
}

/// The stack lists the first dialog of the shared id followed by the parent and reports no child for the parent.
/// The parent's OK closes the hidden child and leaves the first dialog open.
#[trial]
fn a_child_hidden_by_a_dialog_of_its_id_closes_on_its_parents_ok() {
    let mut frames = Frames::new();
    let mut host = DialogHost::new();
    let id = host.open(Probe::<1>::new("shared"));
    let parent = host.open(Probe::<3>::new("parent"));
    host.open_child(Probe::<2>::new("shared"), parent);
    run(&mut host, &mut frames);
    assert_eq!(host.stack().ids().collect::<Vec<_>>(), [id, parent]);
    assert!(!host.stack().has_child(parent));
    assert!(host.confirm_by_id(&frames.ctx, parent));
    assert_eq!(host.take::<Probe<2>>(), Some(DialogResult::Cancel));
    assert!(host.is_open::<Probe<1>>() && !host.is_open::<Probe<2>>());
}

/// When the first dialog of the shared id closes, the child shows on top of its parent. The stack and the list of
/// open dialogs both report the child's parent.
#[trial]
fn a_child_shows_over_its_parent_when_the_first_dialog_of_its_id_closes() {
    let mut frames = Frames::new();
    let mut host = DialogHost::new();
    host.open(Probe::<1>::new("shared"));
    let parent = host.open(Probe::<3>::new("parent"));
    let id = host.open_child(Probe::<2>::new("shared"), parent);
    run(&mut host, &mut frames);
    assert!(host.cancel::<Probe<1>>(&frames.ctx));
    assert_eq!(host.stack().ids().collect::<Vec<_>>(), [parent, id]);
    assert_eq!(host.stack().parent(id), Some(parent));
    assert_eq!(host.open_dialogs().iter().find(|open| open.id == id).and_then(|open| open.parent), Some(parent));
    run(&mut host, &mut frames);
    assert!(host.get::<Probe<2>>().unwrap().top, "the child shows on top");
}

/// The stack reports no child when a dialog opens a child of its own id. The parent's OK closes both dialogs.
#[trial]
fn a_parents_ok_closes_its_child_with_the_same_id() {
    let mut frames = Frames::new();
    let mut host = DialogHost::new();
    let id = host.open(Probe::<1>::new("shared"));
    host.open_child(Probe::<2>::new("shared"), id);
    run(&mut host, &mut frames);
    assert!(!host.stack().has_child(id));
    assert!(host.confirm::<Probe<1>>(&frames.ctx));
    assert!(host.is_empty() && host.stack().is_empty());
    assert_eq!(host.take::<Probe<2>>(), Some(DialogResult::Cancel));
}

/// Children that open before their parent keep their opening order on the stack. Canceling the parent closes both
/// children.
#[trial]
fn children_that_open_before_their_parent_keep_their_order_and_close_with_it() {
    let frames = Frames::new();
    let mut host = DialogHost::new();
    let child = host.open_child(Probe::<2>::new("child"), dialog_id("parent"));
    let sibling = host.open_child(Probe::<1>::new("sibling"), dialog_id("parent"));
    let parent = host.open(Probe::<3>::new("parent"));
    assert_eq!(host.stack().ids().collect::<Vec<_>>(), [child, sibling, parent]);
    assert_eq!(host.stack().parent(child), Some(parent));
    assert_eq!(host.stack().parent(sibling), Some(parent));
    assert!(host.cancel::<Probe<3>>(&frames.ctx));
    assert!(host.is_empty() && host.stack().is_empty());
    assert_eq!(host.take::<Probe<2>>(), Some(DialogResult::Cancel));
    assert_eq!(host.take::<Probe<1>>(), Some(DialogResult::Cancel));
}

/// A modal dialog titled `title` under the id `key`. It closes on Escape. Once `finish` is set, it closes with Cancel
/// in the next second pass of a frame.
struct Modal<const N: usize> {
    key: &'static str,
    title: &'static str,
    finish: bool,
}

impl<const N: usize> Modal<N> {
    fn new(key: &'static str, title: &'static str) -> Self {
        Self { key, title, finish: false }
    }
}

impl<const N: usize> StackDialog for Modal<N> {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id(self.key)
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let shown = Dialog::new(self.title).buttons([FooterButton::new("Cancel", DialogRole::Cancel)]).show(ui, |_, _| {});
        if self.finish && ui.ctx().current_pass_index() > 0 {
            self.finish = false;
            return Some(DialogResult::Cancel);
        }
        shown.output.closed.map(|_| DialogResult::Cancel)
    }
}

/// A parent that finishes in a frame's last pass takes the first dialog of a shared id with it, and the next dialog of
/// that id moves above a modal opened before it. The dialogs of that pass stack in the stack's new order, so an Escape
/// in the next frame reaches the dialog on top of the stack.
#[trial]
fn a_dialog_moved_up_the_stack_in_a_pass_takes_the_next_escape() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let rerun = Rc::new(Cell::new(false));
    let (shown, again) = (Rc::clone(&host), Rc::clone(&rerun));
    let mut fixture = Fixture::new(move |ui| {
        shown.borrow_mut().run(ui);
        if again.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the parent finishes in the second pass");
        }
    });
    let parent = host.borrow_mut().open(Modal::<1>::new("parent", "Parent"));
    let id = host.borrow_mut().open_child(Modal::<2>::new("shared", "Child"), parent);
    let modal = host.borrow_mut().open(Modal::<3>::new("modal", "Between"));
    host.borrow_mut().open(Modal::<4>::new("shared", "Moved up"));
    fixture.idle(6);
    assert!(host.borrow().stack().is_top(modal));
    host.borrow_mut().get_mut::<Modal<1>>().expect("the parent is open").finish = true;
    rerun.set(true);
    fixture.frame(Vec::new());
    rerun.set(false);
    assert_eq!(fixture.passes(), 2, "the parent finishes in the frame's last pass");
    assert!(!host.borrow().is_open::<Modal<1>>() && !host.borrow().is_open::<Modal<2>>(), "the parent and its child close");
    assert_eq!(host.borrow().stack().ids().collect::<Vec<_>>(), [modal, id]);
    fixture.key(egui::Key::Escape, Modifiers::NONE);
    assert!(host.borrow().is_open::<Modal<3>>(), "the modal under the moved dialog stays open");
    assert_eq!(host.borrow_mut().take::<Modal<4>>(), Some(DialogResult::Cancel), "the dialog on top of the stack takes the Escape");
}

/// A dialog holding requests for its app, which never finishes by itself.
struct Emitter {
    actions: Vec<serde_json::Value>,
}

impl StackDialog for Emitter {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("emitter")
    }

    fn show(&mut self, _: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        None
    }

    fn confirm(&mut self, _: &egui::Context) -> Option<()> {
        Some(())
    }

    fn take_actions(&mut self) -> Vec<serde_json::Value> {
        std::mem::take(&mut self.actions)
    }
}

/// A request a dialog raised and the app has not taken reaches the app once, whether the dialog confirmed, was
/// cancelled or was replaced by another of its type.
#[trial]
fn a_dialogs_undrained_actions_survive_every_way_it_closes() {
    let mut frames = Frames::new();
    let mut host = DialogHost::new();
    let id = dialog_id("emitter");
    for way in 0..3 {
        let raised = vec![json!({ "add": way })];
        host.open(Emitter { actions: raised.clone() });
        run(&mut host, &mut frames);
        match way {
            0 => assert!(host.confirm::<Emitter>(&frames.ctx)),
            1 => assert!(host.cancel::<Emitter>(&frames.ctx)),
            _ => {
                host.open(Emitter { actions: Vec::new() });
                assert!(host.cancel::<Emitter>(&frames.ctx));
            }
        }
        assert_eq!(host.take_actions(id), raised, "way {way}");
        assert!(host.take_actions(id).is_empty(), "each action is delivered once");
    }
}

/// A dialog that asks for a `Probe<3>` child in the show after `ask` is set, and finishes with `finish` once set.
struct Asker {
    ask: bool,
    child: Option<ChildDialog>,
    finish: Option<DialogResult<u32>>,
}

impl StackDialog for Asker {
    type Result = u32;

    fn id(&self) -> DialogId {
        dialog_id("asker")
    }

    fn show(&mut self, _: &mut Ui, _: &DialogStack) -> Option<DialogResult<u32>> {
        if std::mem::take(&mut self.ask) {
            self.child = Some(ChildDialog::new(Probe::<3>::new("asked")));
        }
        self.finish.take()
    }

    fn take_child(&mut self) -> Option<ChildDialog> {
        self.child.take()
    }
}

/// A child a dialog asks for in its show opens over it, once, and shows from the next pass; a dialog that finishes in
/// the show that asked takes its request with it.
#[trial]
fn a_child_a_dialog_asks_for_opens_over_it_once() {
    let mut frames = Frames::new();
    let mut host = DialogHost::new();
    let asker = host.open(Asker { ask: false, child: None, finish: None });
    run(&mut host, &mut frames);
    assert!(!host.is_open::<Probe<3>>(), "no request, no child");

    host.get_mut::<Asker>().unwrap().ask = true;
    run(&mut host, &mut frames);
    assert!(host.is_open::<Probe<3>>(), "the request opens the child in the run of the show that asked");
    assert_eq!(host.get::<Probe<3>>().unwrap().shows, 0, "a child opened during the run shows from the next pass");
    let parent = host.open_dialogs().into_iter().find(|open| open.id == dialog_id("asked")).and_then(|open| open.parent);
    assert_eq!(parent, Some(asker));

    run(&mut host, &mut frames);
    assert_eq!(host.get::<Probe<3>>().unwrap().shows, 1);
    assert_eq!(host.open_dialogs().len(), 2, "the request is taken once");

    assert!(host.cancel::<Probe<3>>(&frames.ctx));
    let dialog = host.get_mut::<Asker>().unwrap();
    dialog.ask = true;
    dialog.finish = Some(DialogResult::Cancel);
    run(&mut host, &mut frames);
    assert!(host.is_empty(), "a dialog that finished does not leave its child open");
}

/// A child that asks for a child of its own in a later pass opens it over itself: the new dialog holds no dialog, the
/// asking child keeps its own parent, and both stay shown under it.
#[trial]
fn a_child_that_asks_for_a_child_in_a_later_pass_keeps_its_own_parent() {
    let mut frames = Frames::new();
    let mut host = DialogHost::new();
    let below = host.open(Probe::<1>::new("below"));
    let asker = host.open_child(Asker { ask: false, child: None, finish: None }, below);
    run(&mut host, &mut frames);

    host.get_mut::<Asker>().unwrap().ask = true;
    run(&mut host, &mut frames);
    let asked = dialog_id("asked");
    let parents = |host: &DialogHost| host.open_dialogs().into_iter().map(|open| (open.id, open.parent)).collect::<Vec<_>>();
    assert_eq!(parents(&host), [(below, None), (asker, Some(below)), (asked, Some(asker))], "each dialog sits over the one it was opened from");
    assert!(!host.stack().has_child(asked), "the new dialog holds no dialog");

    let shown = host.get::<Probe<1>>().unwrap().shows;
    run(&mut host, &mut frames);
    let (below_probe, asked_probe) = (host.get::<Probe<1>>().unwrap(), host.get::<Probe<3>>().unwrap());
    assert_eq!(below_probe.shows, shown + 1, "the dialog under the asking child still shows");
    assert!(asked_probe.top && !below_probe.top, "the new dialog is on top");

    assert!(host.cancel::<Probe<3>>(&frames.ctx));
    run(&mut host, &mut frames);
    assert_eq!(parents(&host), [(below, None), (asker, Some(below))], "closing the new dialog leaves the asking child over its parent");
    assert!(host.stack().is_top(asker));
}

/// A story of a hosted alert whose title is the story's `title` knob.
fn titled_alert(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let title = *data.value("title", "Could not open");
    hosted(ui, data, title, || HostedAlert::new(Alert::new(title, "The file is damaged.")))
}

#[trial]
fn a_story_knob_reaches_its_open_hosted_dialog() {
    let mut fixture = Fixture::story(&Story::new("titled_alert", titled_alert));
    fixture.idle(6);
    assert!(fixture.by_label("Could not open").is_some(), "the story opens its dialog");
    assert!(fixture.take_outputs().last().is_some_and(|output| output.id.is_some()), "the story reports the open dialog's facts");
    *fixture.data().value("title", "Could not open") = "Could not save";
    fixture.idle(6);
    assert!(fixture.by_label("Could not save").is_some(), "the changed knob shows in the open dialog");
    assert!(fixture.by_label("Could not open").is_none(), "the dialog of the old knob value is gone");
}

#[trial]
fn a_hosted_alert_answers_ok_however_it_closes_and_opens_again() {
    let host = std::rc::Rc::new(std::cell::RefCell::new(DialogHost::new()));
    let shown = std::rc::Rc::clone(&host);
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| shown.borrow_mut().run(ui));
    for key in [egui::Key::Enter, egui::Key::Escape] {
        host.borrow_mut().open(HostedAlert::new(Alert::new("Could not open", "The file is damaged.")));
        fixture.idle(6);
        assert!(fixture.by_label("Could not open").is_some(), "the alert shows on the host before {key:?}");
        fixture.key(key, egui::Modifiers::NONE).idle(4);
        assert!(host.borrow().is_empty(), "{key:?} closes the alert");
        assert_eq!(host.borrow_mut().take::<HostedAlert>(), Some(DialogResult::Ok(())), "{key:?} answers OK");
    }
}

/// The alert reserves the requested room for a warning icon beside its accessible message.
#[trial]
fn an_alert_can_show_a_large_warning_icon_beside_its_message() {
    let offset = |size: IconExtent| {
        let mut fixture = Fixture::new(move |ui| {
            let _ =
                Alert::new("Invalid entry", "Use a number.").icon(craft_behavior::IconId::new("info")).icon_tone(Tone::Warn).icon_size(size).show(ui);
        });
        fixture.settle();
        let at = |text: &str| fixture.texts().iter().find(|run| run.text == text).expect("painted text").rect.left();
        assert!(fixture.by_label("Use a number.").is_some());
        at("Use a number.") - at("Invalid entry")
    };
    assert!(offset(IconExtent::Message) > offset(IconExtent::Control), "the large step gives the icon more room than the default");
}

/// With plain dismissal keys, Enter on a focused control that takes it acts on that control and does not accept the
/// alert.
#[trial]
fn an_alert_with_plain_dismissal_keys_leaves_enter_to_a_focused_control() {
    use egui::Key;

    let host = std::rc::Rc::new(std::cell::RefCell::new(DialogHost::new()));
    let shown = std::rc::Rc::clone(&host);
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| shown.borrow_mut().run(ui));
    host.borrow_mut()
        .open(HostedAlert::new(Alert::new("Invalid entry", "Use a number.").details("More", "The field holds text.").plain_dismissal_keys(true)));
    fixture.idle(6);
    assert!(fixture.by_label("The field holds text.").is_none(), "the details start closed");
    let on_header = |fixture: &Fixture| fixture.tree().name_of(fixture.tree().focused_key()) == Some("More");
    for _ in 0..6 {
        if on_header(&fixture) {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    }
    assert!(on_header(&fixture), "Tab reaches the details header");
    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    assert!(!host.borrow().is_empty(), "Enter on the header leaves the alert open");
    assert!(fixture.by_label("The field holds text.").is_some(), "Enter opens the details");
}

/// With plain dismissal keys, a Tab and the Enter after it in one input batch reach the control Tab focused.
#[trial]
fn an_alert_with_plain_dismissal_keys_gives_enter_after_tab_in_one_batch_to_the_focused_control() {
    use egui::{Event, Key};

    let host = std::rc::Rc::new(std::cell::RefCell::new(DialogHost::new()));
    let shown = std::rc::Rc::clone(&host);
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| shown.borrow_mut().run(ui));
    host.borrow_mut()
        .open(HostedAlert::new(Alert::new("Invalid entry", "Use a number.").details("More", "The field holds text.").plain_dismissal_keys(true)));
    fixture.idle(6);
    assert!(fixture.by_label("The field holds text.").is_none(), "the details start closed");
    let press = |key, pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    // Shift+Tab takes focus from OK back to the details header.
    let shifted = |key, pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::SHIFT };
    fixture.frame(vec![shifted(Key::Tab, true), shifted(Key::Tab, false), press(Key::Enter, true), press(Key::Enter, false)]);
    fixture.idle(4);
    assert!(!host.borrow().is_empty(), "Enter after Tab leaves the alert open");
    assert!(fixture.by_label("The field holds text.").is_some(), "Enter after Tab in the same batch opens the details");
}

/// With plain dismissal keys, a plain Enter read in the frame that applies a focus request made between passes reaches
/// the control the request focuses.
#[trial]
fn an_alert_with_plain_dismissal_keys_gives_enter_after_a_pending_focus_request_to_the_focused_control() {
    use craft_ui::runtime::focus::{FocusTarget, request};
    use egui::{Event, Key};

    let host = std::rc::Rc::new(std::cell::RefCell::new(DialogHost::new()));
    let shown = std::rc::Rc::clone(&host);
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| shown.borrow_mut().run(ui));
    host.borrow_mut()
        .open(HostedAlert::new(Alert::new("Invalid entry", "Use a number.").details("More", "The field holds text.").plain_dismissal_keys(true)));
    fixture.idle(6);
    assert!(fixture.by_label("The field holds text.").is_none(), "the details start closed");
    let on_header = |fixture: &Fixture| fixture.tree().name_of(fixture.tree().focused_key()) == Some("More");
    for _ in 0..6 {
        if on_header(&fixture) {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    }
    assert!(on_header(&fixture), "Tab reaches the details header");
    let (header, part) = fixture.focused_stop().expect("the header holds focus");
    let target = part.map_or(FocusTarget::Id(header), |part| FocusTarget::Part(header, part));
    // Focus leaves the header, then a request between passes brings it back in the frame that reads the Enter.
    for _ in 0..6 {
        if !on_header(&fixture) {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    }
    assert!(!on_header(&fixture), "focus has left the details header");
    request(fixture.ctx(), target);
    let press = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    fixture.frame(vec![press(true), press(false)]);
    fixture.idle(4);
    assert!(!host.borrow().is_empty(), "Enter after the request leaves the alert open");
    assert!(fixture.by_label("The field holds text.").is_some(), "Enter after the request opens the details");
}

/// An alert opened by a keyboard action can wait for a new, plain Enter press.
#[trial]
fn an_alert_can_require_plain_dismissal_keys() {
    use egui::{Event, Key, Modifiers};

    let host = std::rc::Rc::new(std::cell::RefCell::new(DialogHost::new()));
    let shown = std::rc::Rc::clone(&host);
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| shown.borrow_mut().run(ui));
    for accept in [Key::Enter, Key::Escape, Key::Space] {
        host.borrow_mut().open(HostedAlert::new(Alert::new("Invalid entry", "Use a number.").plain_dismissal_keys(true)));
        fixture.idle(6);
        for key in [Key::Enter, Key::Escape] {
            for modifiers in [Modifiers::SHIFT, Modifiers::ALT, Modifiers::CTRL, Modifiers::COMMAND] {
                fixture.key(key, modifiers).idle(2);
                assert!(!host.borrow().is_empty(), "modified {key:?} leaves the alert open: {modifiers:?}");
            }
            let held = |pressed| Event::Key { key, physical_key: None, pressed, repeat: pressed, modifiers: Modifiers::NONE };
            fixture.frame(vec![held(true), held(false)]);
            fixture.idle(2);
            assert!(!host.borrow().is_empty(), "a held {key:?} does not acknowledge a new alert");
        }
        fixture.key(accept, Modifiers::NONE).idle(3);
        assert_eq!(host.borrow_mut().take::<HostedAlert>(), Some(DialogResult::Ok(())), "plain {accept:?} acknowledges it");
    }
}

/// A hosted dialog that leaves its open state to the dialog shell (no `opened` binding); its OK closes it.
struct SelfClosing;

impl StackDialog for SelfClosing {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("self-closing")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let shown = Dialog::new("Reopen probe").buttons([FooterButton::new("OK", DialogRole::Accept)]).show(ui, |_, _| {});
        shown.output.closed.map(|_| DialogResult::Ok(()))
    }
}

/// A dialog whose shell closed itself (its OK wrote its own open state closed) shows again when the host opens it
/// again under the same id: the host forgets the open state of a dialog it removes.
#[trial]
fn a_dialog_that_closed_itself_shows_when_opened_again() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = running(&host);
    for round in 0..2 {
        host.borrow_mut().open(SelfClosing);
        fixture.idle(6);
        assert!(fixture.by_label("Reopen probe").is_some(), "open {round}: the dialog shows");
        let ok = fixture.by_label("OK").expect("the OK button is shown");
        fixture.click(&ok).idle(4);
        assert!(host.borrow().is_empty(), "open {round}: OK closes the dialog");
        assert_eq!(host.borrow_mut().take::<SelfClosing>(), Some(DialogResult::Ok(())), "open {round}: OK answers");
        assert!(fixture.by_label("Reopen probe").is_none(), "open {round}: the closed dialog is gone");
    }
}

/// The same for a dialog in a window of its own: the host forgets the open state that the dialog wrote there.
#[trial]
fn a_dialog_that_closed_itself_in_its_own_window_shows_when_opened_again() {
    use craft_ui::testing::input::key_press;

    let windows = dialog_windows();
    let mut host = DialogHost::new();
    for round in 0..2 {
        host.open(SelfClosing);
        let window = dialog_window(&windows, &mut host).expect("the dialog shows in its own window each time it opens");
        windows.focus(window);
        windows.frame(vec![], vec![key_press(egui::Key::Enter, Modifiers::NONE)], |ui| host.run(ui));
        assert_eq!(dialog_window(&windows, &mut host), None, "open {round}: OK closes the dialog with its window");
        assert_eq!(host.take::<SelfClosing>(), Some(DialogResult::Ok(())), "open {round}: OK answers");
    }
}

/// Automation cannot change the unsaved question's choice or its "Apply to All" box while an answer waits, as a
/// programmatic OK cannot: the fields keep reporting the answer that waits.
#[trial]
fn the_unsaved_questions_fields_refuse_changes_while_an_answer_waits() {
    let (host, mut fixture) = held_question();
    let ctx = fixture.ctx().clone();
    let before = with_question(&host, |question| question.json_fields());
    with_question(&host, |question| question.hold(true));
    fixture.idle(2);
    for (field, value) in [("choice", json!("dontSave")), ("applyToAll", json!(true))] {
        let refused = with_question(&host, |question| question.set_json_field(&ctx, field, value));
        assert!(refused.is_err(), "{field} takes no change while the app saves");
    }
    assert_eq!(with_question(&host, |question| question.json_fields()), before, "the fields still report the waiting answer");
    with_question(&host, |question| question.hold(false));
    fixture.idle(2);
    assert_eq!(with_question(&host, |question| question.set_json_field(&ctx, "choice", json!("dontSave"))), Ok(()), "the choice takes changes again");
}

/// The host shows the first open dialog of an id. Another dialog of that id that closes, by a cancel or by a replacing
/// open of its type, leaves the shown dialog's layers alone: the shown dialog stays on screen and keeps the focus.
#[trial]
fn closing_a_dialog_that_shares_the_shown_ones_id_keeps_its_focus() {
    let (host, mut fixture) = unsaved_question(Os::Mac, CloseScope::Revert);
    let id = host.borrow().open_dialogs()[0].id;
    let revert = fixture.by_label("Revert").expect("Revert shows");
    for _ in 0..6 {
        if fixture.tree().focused_key() == revert.node {
            break;
        }
        fixture.key(egui::Key::Tab, Modifiers::NONE).idle(2);
    }
    assert_eq!(fixture.tree().focused_key(), revert.node, "Tab reaches Revert");
    for replace in [false, true] {
        host.borrow_mut().open(Shadow(id));
        fixture.idle(4);
        if replace {
            host.borrow_mut().open(Shadow(id));
        }
        let ctx = fixture.ctx().clone();
        assert!(host.borrow_mut().cancel::<Shadow>(&ctx));
        fixture.idle(4);
        assert!(host.borrow().is_open::<HostedUnsavedChangesDialog>(), "the shown dialog stays open (replace: {replace})");
        assert_eq!(fixture.tree().focused_key(), revert.node, "Revert keeps the focus (replace: {replace})");
    }
}

/// A dialog that shows nothing, under the id it is given.
struct Shadow(DialogId);

impl StackDialog for Shadow {
    type Result = ();

    fn id(&self) -> DialogId {
        self.0
    }

    fn show(&mut self, _: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        None
    }
}

/// Automation answers the recovery prompt through its `choice` field: Discard is reachable, Recover is refused while
/// the document is blocked, and a value that is no answer is refused.
#[trial]
fn automation_answers_a_recovery_prompt_with_discard() {
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();
    let age = Duration::from_secs(300);

    let blocked = RecoveredDocument::new("poster", "poster.psd", age).blocked("Stop recording first");
    let id = host.open(RecoveryDialog::new(blocked));
    assert!(host.set_json_field(&ctx, id, "choice", json!("recover")).is_err(), "a blocked document refuses recover");
    assert!(host.set_json_field(&ctx, id, "choice", json!("maybe")).is_err(), "an unknown choice is refused");
    assert!(host.set_json_field(&ctx, id, "other", json!("discard")).is_err(), "an unknown field is refused");
    assert_eq!(host.set_json_field(&ctx, id, "choice", json!("discard")), Ok(()));
    assert!(host.confirm_by_id(&ctx, id));
    assert!(matches!(
        host.take::<RecoveryDialog>(),
        Some(DialogResult::Ok(RecoveryChoice { answer: RecoveryAnswer::Discard, apply_to_all: false, .. }))
    ));

    let id = host.open(RecoveryDialog::new(RecoveredDocument::new("poster", "poster.psd", age)));
    assert!(host.confirm_by_id(&ctx, id));
    assert!(
        matches!(host.take::<RecoveryDialog>(), Some(DialogResult::Ok(RecoveryChoice { answer: RecoveryAnswer::Recover, apply_to_all: false, .. }))),
        "Recover is the default choice"
    );
}

/// A refused list that chose Discard and a document that cannot be recovered leaves the first document and Recover.
#[trial]
fn a_refused_list_leaves_the_recovery_choice_and_the_chosen_document() {
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();
    let age = Duration::from_secs(300);
    let documents =
        [RecoveredDocument::new("poster", "poster.psd", age), RecoveredDocument::new("flyer", "flyer.psd", age).blocked("Stop recording first")];
    let id = host.open(RecoveryDialog::sessions(documents).expect("two documents"));
    let listed = |host: &DialogHost| host.open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields);
    let before = listed(&host);
    let list =
        [("choice", json!("discard")), ("document", json!("flyer")), ("noSuchField", json!(1))].map(|(field, value)| (field.to_owned(), value));
    let refused = host.set_json_fields(&ctx, id, &list);
    assert!(refused.as_ref().is_err_and(|message| message.contains("noSuchField")), "the unknown field refuses the list: {refused:?}");
    assert_eq!(listed(&host), before);
    assert!(host.confirm_by_id(&ctx, id));
    assert!(matches!(host.take::<RecoveryDialog>(), Some(DialogResult::Ok(RecoveryChoice { answer: RecoveryAnswer::Recover, .. }))));
}

/// A prompt given an automation key is listed under it while open and keeps its answer under it, so automation finds
/// the question and the app tells which command asked it.
#[trial]
fn a_keyed_prompt_is_listed_and_answered_under_its_key() {
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();
    let id = host.open(StandardPrompt::new(PromptKind::TrashVectorMask).automation_key("trashVectorMask"));
    let listed = host.open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.key);
    assert_eq!(listed.as_deref(), Some("trashVectorMask"), "the open prompt is listed under its key");
    assert!(host.confirm_by_id(&ctx, id));
    let (_, key) = host.take_keyed::<StandardPrompt>().expect("the prompt answered");
    assert_eq!(key.as_deref(), Some("trashVectorMask"), "the answer is kept under the prompt's key");
}

/// A job window that answered Cancel shows again when the app draws it for the next job.
#[trial]
fn a_job_window_shows_again_for_the_next_job_after_cancel() {
    let drawing = Rc::new(Cell::new(true));
    let answered = Rc::new(Cell::new(None));
    let (on, got) = (Rc::clone(&drawing), Rc::clone(&answered));
    let mut fixture = Fixture::new(move |ui| {
        if on.get()
            && let Some(answer) = JobProgress::new("Exporting", "Page 1 of 3").show(ui).answer
        {
            got.set(Some(answer));
        }
    });
    fixture.idle(6);
    assert!(fixture.by_label("Exporting").is_some(), "the window shows for the first job");
    let cancel = fixture.by_label("Cancel").expect("the window has Cancel");
    fixture.click(&cancel).idle(4);
    assert_eq!(answered.get(), Some(JobAnswer::Cancel));

    drawing.set(false);
    fixture.idle(3);
    assert!(fixture.by_label("Exporting").is_none(), "the window is gone while no job wants it");
    drawing.set(true);
    fixture.idle(6);
    assert!(fixture.by_label("Exporting").is_some(), "the window shows for the next job");
}

/// A prompt with no default answer (a job window's Cancel and Continue in Background) opens with no button focused, so
/// Enter answers nothing; Escape still answers Cancel.
#[trial]
fn a_prompt_without_a_default_answer_opens_with_no_button_focused() {
    let answered = Rc::new(Cell::new(None));
    let got = Rc::clone(&answered);
    let mut fixture = Fixture::new(move |ui| {
        if let Some(answer) = JobProgress::new("Exporting", "Page 1 of 3").can_hide(true).show(ui).answer {
            got.set(Some(answer));
        }
    });
    fixture.idle(6);
    assert!(fixture.by_label("Continue in Background").is_some(), "the window has a second answer");
    assert_eq!(fixture.focused(), None, "no button has the focus");
    fixture.key(egui::Key::Enter, Modifiers::NONE).idle(2);
    assert_eq!(answered.get(), None, "Enter answers nothing");
    fixture.key(egui::Key::Escape, Modifiers::NONE).idle(2);
    assert_eq!(answered.get(), Some(JobAnswer::Cancel));
}

/// A job window is not a dialog that asks: an app that draws it only while no such dialog is open draws it in every
/// pass, and the window still counts as a modal layer. A prompt with an answer counts as asking.
#[trial]
fn a_job_window_is_a_modal_layer_that_asks_nothing() {
    let (passes, drawn) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (all, shown) = (Rc::clone(&passes), Rc::clone(&drawn));
    let mut fixture = Fixture::new(move |ui| {
        all.set(all.get() + 1);
        if !any_open(ui.ctx(), OpenFilter::Asks) {
            JobProgress::new("Exporting", "Page 1 of 3").show(ui);
            shown.set(shown.get() + 1);
        }
    });
    fixture.idle(6);
    assert_eq!(drawn.get(), passes.get(), "the window is drawn in every pass");
    assert!(fixture.by_label("Exporting").is_some(), "the window shows");
    assert!(any_open(fixture.ctx(), OpenFilter::Modal), "the window is a modal layer");
    assert!(!any_open(fixture.ctx(), OpenFilter::Asks), "the window asks nothing");

    let mut fixture = Fixture::new(|ui| {
        Prompt::new("Replace the file?", "A file with this name exists.").answers([FooterButton::new("Replace", DialogRole::Accept)]).show(ui);
    });
    fixture.idle(6);
    assert!(any_open(fixture.ctx(), OpenFilter::Asks), "a prompt with an answer asks");
}

const BAND: PartKey = PartKey::new("band");

/// A style with no look.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
struct PlainStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// An app's own title bar: one drag area of the window.
#[derive(craft_ui::contract::Component)]
struct DragBar {
    #[common]
    common: Common,
}

impl Component for DragBar {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: DragBarStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        vec2(400.0, 32.0)
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.part(BAND, rect).sense(Sense::DRAG).exclusive(WindowHit::Move).pointer_only("the window command set moves the window");
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A hosted modal over the window's title bar shows drag strips above itself, which lift its family into the modal
/// chrome class.
#[trial]
fn a_hosted_modal_over_the_title_bar_shows_drag_strips() {
    for placement in [DialogPlacement::Layer, DialogPlacement::Viewport] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| {
            DragBar { common: Common::new() }.id_salt("bar").show(ui);
            shown.borrow_mut().run(ui);
        });
        fixture.chrome(WindowChrome::Integrated);
        fixture.ctx().set_embed_viewports(true);
        let mut root = craft_ui::runtime::env::RootEnv::default();
        root.values.set(placement);
        fixture.root(root);
        host.borrow_mut().open(StandardPrompt::new(PromptKind::TrashMask));
        fixture.idle(6);
        let moves = WindowHost::of(fixture.ctx()).caption_regions(ViewportId::ROOT).map_or(0, |regions| regions.moves.len());
        assert!(moves > 1, "the hosted modal shows a drag strip over the bar with {placement:?}");
    }
}

/// `run` shows every open dialog once per pass, a frame's second pass included, and the child over its parent is on
/// top.
#[trial]
fn the_run_shows_each_dialog_once_per_pass() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let rerun = Rc::new(Cell::new(false));
    let (shown, again) = (Rc::clone(&host), Rc::clone(&rerun));
    let mut fixture = Fixture::new(move |ui| {
        shown.borrow_mut().run(ui);
        if again.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the frame runs twice");
        }
    });
    let below = host.borrow_mut().open(Probe::<1>::new("below"));
    host.borrow_mut().open_child(Probe::<2>::new("over"), below);
    let mut passes = 0;
    for frame in 0..5 {
        rerun.set(frame % 2 == 1);
        passes += fixture.frame(Vec::new()).passes();
    }
    assert!(passes > 5, "some frames ran a second pass");
    let host = host.borrow();
    let (below, over) = (host.get::<Probe<1>>().expect("open"), host.get::<Probe<2>>().expect("open"));
    assert_eq!((below.shows, over.shows), (passes, passes));
    assert!(over.top && !below.top, "the child over its parent is on top");
}

/// A real child dialog must be visible and accessible over its hosted parent.
#[trial]
fn a_hosted_child_dialog_is_visible() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = running(&host);
    let parent = host.borrow_mut().open(SelfClosing);
    fixture.idle(6);
    host.borrow_mut().open_child(HostedAlert::new(Alert::new("Child notice", "Child message")), parent);
    fixture.idle(6);
    assert!(fixture.by_label("Child notice").is_some(), "the child is accessible");
    assert!(fixture.texts().iter().any(|text| text.text == "Child message"), "the child is painted");
}

/// The startup queue opens its modals one at a time, in stage order, each once nothing else is open.
#[trial]
fn a_startup_modal_waits_for_the_open_dialogs_and_opens_in_stage_order() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = running(&host);
    host.borrow_mut().open(Probe::<1>::new("open"));
    host.borrow_mut().enqueue(StartupStage::Update, Probe::<4>::new("update"));
    host.borrow_mut().enqueue(StartupStage::Warning, Probe::<3>::new("warning"));
    fixture.idle(3);
    {
        let host = host.borrow();
        assert!(host.is_open::<Probe<1>>() && !host.is_open::<Probe<3>>() && !host.is_open::<Probe<4>>(), "the queue waits for the open dialog");
    }

    host.borrow_mut().get_mut::<Probe<1>>().expect("open").finish = Some(DialogResult::Ok(1));
    fixture.idle(3);
    {
        let host = host.borrow();
        assert!(!host.is_open::<Probe<1>>() && host.is_open::<Probe<3>>(), "the warning opens once the dialog closes");
        assert!(!host.is_open::<Probe<4>>(), "the update queued first waits for the earlier stage");
    }

    host.borrow_mut().get_mut::<Probe<3>>().expect("open").finish = Some(DialogResult::Ok(3));
    fixture.idle(3);
    assert!(host.borrow().is_open::<Probe<4>>(), "the update opens after the warning");
}

/// A modeless dialog does not hold back the startup queue: a queued modal opens beside it, and one queued behind a
/// modal opens when that modal closes while the modeless dialog stays open.
#[trial]
fn a_startup_modal_opens_beside_a_modeless_dialog() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = running(&host);
    host.borrow_mut().open(Tool { modeless: true });
    host.borrow_mut().enqueue(StartupStage::Warning, Probe::<3>::new("warning"));
    fixture.idle(3);
    {
        let host = host.borrow();
        assert!(host.is_open::<Tool>() && host.is_open::<Probe<3>>(), "the warning opens beside the modeless dialog");
    }

    host.borrow_mut().enqueue(StartupStage::Update, Probe::<4>::new("update"));
    fixture.idle(3);
    assert!(!host.borrow().is_open::<Probe<4>>(), "the update waits while the warning is open");
    host.borrow_mut().get_mut::<Probe<3>>().expect("open").finish = Some(DialogResult::Ok(3));
    fixture.idle(3);
    let host = host.borrow();
    assert!(host.is_open::<Tool>() && host.is_open::<Probe<4>>(), "the update opens once the warning closes");
}

/// The platform's chords answer Don't Save on the unsaved-changes question and the app sees no press: Cmd+D on
/// macOS, Ctrl+D or Alt with the button's letter ("Don't Save" takes D) on Windows and Linux. macOS has no Alt chord.
#[trial]
fn the_platform_chords_answer_dont_save() {
    let cases = [
        (Os::Mac, egui::Key::D, Modifiers::COMMAND, true),
        (Os::Linux, egui::Key::D, Modifiers::COMMAND, true),
        (Os::Windows, egui::Key::D, Modifiers::COMMAND, true),
        (Os::Linux, egui::Key::D, Modifiers::ALT, true),
        (Os::Mac, egui::Key::D, Modifiers::ALT, false),
    ];
    for (os, key, mods, answers) in cases {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let app_saw_key = Rc::new(Cell::new(false));
        let (shown, saw) = (Rc::clone(&host), Rc::clone(&app_saw_key));
        let mut fixture = Fixture::new(move |ui| {
            let pressed =
                ui.input(|input| input.events.iter().any(|event| matches!(event, egui::Event::Key { key: k, pressed: true, .. } if *k == key)));
            saw.set(saw.get() || pressed);
            shown.borrow_mut().run(ui);
        });
        fixture.os(os);
        host.borrow_mut().open(HostedUnsavedChangesDialog::new(UnsavedChangesDialog::new(CloseScope::Close, "poster.psd")));
        fixture.idle(6);
        fixture.key(key, mods).idle(4);
        let result = host.borrow_mut().take::<HostedUnsavedChangesDialog>();
        if answers {
            assert_eq!(
                result.and_then(DialogResult::ok).map(|answer| answer.answer),
                Some(CloseAnswer::DontSave),
                "{os:?}: {mods:?}+{key:?} answers Don't Save"
            );
            assert!(!app_saw_key.get(), "{os:?}: the press reaches nothing but the question");
        } else {
            assert!(result.is_none() && host.borrow().is_open::<HostedUnsavedChangesDialog>(), "{os:?}: {mods:?}+{key:?} leaves the question open");
        }
    }
}

/// A long document name must remain within the unsaved question's dialog.
#[trial]
fn unsaved_question_keeps_long_text_inside_its_dialog() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = running(&host);
    fixture.room(vec2(820.0, 520.0));
    host.borrow_mut().open(HostedUnsavedChangesDialog::new(UnsavedChangesDialog::new(
        CloseScope::Close,
        "WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWW.pdf",
    )));
    fixture.idle(6);
    // The question is an alert dialog (upstream's role for the unsaved question).
    let dialog = fixture.by_role(Role::ALERT_DIALOG).first().expect("the question").rect;
    assert!(dialog.left() >= 0.0 && dialog.right() <= 820.0, "the question stays on screen: {dialog:?}");
    let runs = fixture.texts();
    let message = runs.iter().find(|run| run.text.contains("WWWWWWWW")).expect("the document name is painted");
    assert!(message.rect.left() >= dialog.left() && message.rect.right() <= dialog.right(), "message {:?} exceeds dialog {dialog:?}", message.rect);
}

/// The unsaved-changes question for `scope` on a dialog host under `os`, shown for a few passes.
fn unsaved_question(os: Os, scope: CloseScope) -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = running(&host);
    fixture.os(os);
    host.borrow_mut().open(HostedUnsavedChangesDialog::new(UnsavedChangesDialog::new(scope, "poster.psd")));
    fixture.idle(6);
    (host, fixture)
}

/// Those of the buttons `names` that show, from the start edge.
fn left_to_right<'n>(fixture: &Fixture, names: &[&'n str]) -> Vec<&'n str> {
    let mut shown: Vec<(f32, &'n str)> = names.iter().filter_map(|&name| fixture.by_label(name).map(|button| (button.rect.left(), name))).collect();
    shown.sort_by(|a, b| a.0.total_cmp(&b.0));
    shown.into_iter().map(|(_, name)| name).collect()
}

/// The answer the host's unsaved-changes question gave, taking it.
fn unsaved_answer(host: &Rc<RefCell<DialogHost>>) -> Option<CloseAnswer> {
    host.borrow_mut().take::<HostedUnsavedChangesDialog>().and_then(DialogResult::ok).map(|answer| answer.answer)
}

/// The unsaved-changes question asks in the same words and the same order on every platform, Windows included: under
/// the "Unsaved changes" title, exactly Don't Save, Cancel and Save from the start edge (never Yes or No), for closing
/// and for quitting.
#[trial]
fn the_unsaved_question_asks_dont_save_cancel_save_on_every_platform() {
    for scope in [CloseScope::Close, CloseScope::Quit] {
        for os in [Os::Windows, Os::Linux, Os::Mac] {
            let (_host, fixture) = unsaved_question(os, scope);
            let dialog = *fixture.by_role(Role::ALERT_DIALOG).first().unwrap_or_else(|| panic!("{os:?} {scope:?}: the question shows"));
            assert_eq!(fixture.tree().name_of(dialog.node), Some("Unsaved changes"), "{os:?} {scope:?}: one title");
            for word in ["Yes", "No"] {
                assert!(fixture.by_label(word).is_none(), "{os:?} {scope:?}: no {word} button");
            }
            let order = left_to_right(&fixture, &["Save", "Don't Save", "Cancel"]);
            assert_eq!(order, ["Don't Save", "Cancel", "Save"], "{os:?} {scope:?}: Don't Save, Cancel, Save on every platform");
        }
    }
}

/// Save is the default of the unsaved-changes question on every platform: it has the focus first and Enter answers
/// it. Don't Save, which discards the edits, never has the focus first. Escape answers Cancel.
#[trial]
fn save_is_the_unsaved_questions_default_and_dont_save_never_is() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        for scope in [CloseScope::Close, CloseScope::Quit] {
            let (host, mut fixture) = unsaved_question(os, scope);
            let save = reply(&fixture, |words| &words.unsaved_save);
            let dont_save = fixture.by_label("Don't Save").expect("Don't Save shows");
            let focused = fixture.tree().focused_key();
            assert!(focused == save.node && focused != dont_save.node, "{os:?} {scope:?}: Save has the focus first, not Don't Save");
            fixture.key(egui::Key::Enter, Modifiers::NONE).idle(4);
            assert_eq!(unsaved_answer(&host), Some(CloseAnswer::Save), "{os:?} {scope:?}: Enter answers Save");
        }
        let (host, mut fixture) = unsaved_question(os, CloseScope::Close);
        fixture.key(egui::Key::Escape, Modifiers::NONE).idle(4);
        assert_eq!(unsaved_answer(&host), Some(CloseAnswer::Cancel), "{os:?}: Escape answers Cancel");
    }
}

/// Reverting can't be answered by accident: on every platform it asks Cancel, then Revert, Revert in the danger look;
/// Cancel has the focus first, Enter with or without modifiers answers nothing even with the focus on Revert, and
/// Escape answers Cancel. A click on Revert still answers Don't Save.
#[trial]
fn the_revert_question_asks_cancel_then_revert_and_enter_answers_nothing() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let (host, mut fixture) = unsaved_question(os, CloseScope::Revert);
        assert_eq!(left_to_right(&fixture, &["Revert", "Cancel", "Save", "Don't Save"]), ["Cancel", "Revert"], "{os:?}: Cancel, then Revert");
        let (cancel, revert) = (fixture.by_label("Cancel").expect("Cancel shows"), fixture.by_label("Revert").expect("Revert shows"));
        assert_eq!(fixture.tree().focused_key(), cancel.node, "{os:?}: Cancel has the focus first");
        fixture.key(egui::Key::Enter, Modifiers::NONE).idle(4);
        assert_eq!(unsaved_answer(&host), None, "{os:?}: Enter on Cancel answers nothing");
        assert!(host.borrow().is_open::<HostedUnsavedChangesDialog>(), "{os:?}: Enter leaves the question open");
        for _ in 0..6 {
            if fixture.tree().focused_key() == revert.node {
                break;
            }
            fixture.key(egui::Key::Tab, Modifiers::NONE).idle(2);
        }
        assert_eq!(fixture.tree().focused_key(), revert.node, "{os:?}: Tab reaches Revert");
        for mods in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::ALT, Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT] {
            fixture.key(egui::Key::Enter, mods).idle(4);
            assert_eq!(unsaved_answer(&host), None, "{os:?}: {mods:?}+Enter on Revert answers nothing");
            assert!(host.borrow().is_open::<HostedUnsavedChangesDialog>(), "{os:?}: {mods:?}+Enter leaves the question open");
        }
        fixture.key(egui::Key::Escape, Modifiers::NONE).idle(4);
        assert_eq!(unsaved_answer(&host), Some(CloseAnswer::Cancel), "{os:?}: Escape answers Cancel");
    }

    let (host, mut fixture) = unsaved_question(Os::Mac, CloseScope::Revert);
    let seen: Vec<craft_theme::Variant> =
        fixture.styles_of(std::any::type_name::<craft_ui::buttons::Button<'static>>()).iter().map(|style| style.variant).collect();
    assert!(seen.contains(&craft_theme::Variant::DANGER), "Revert is in the danger look: {seen:?}");
    assert!(!seen.contains(&craft_theme::Variant::PRIMARY), "no button is the accented default: {seen:?}");
    let revert = fixture.by_label("Revert").expect("Revert shows");
    fixture.click(&revert).idle(4);
    assert_eq!(unsaved_answer(&host), Some(CloseAnswer::DontSave), "Revert answers Don't Save");
}

/// Under `RevertAnswerLook::Accent` the revert question shows Revert as its accented answer, in no danger look, and
/// focuses no button first; its keys stay those of the danger look: Enter answers nothing, Escape answers Cancel, and a
/// click on Revert answers Don't Save.
#[trial]
fn an_accent_revert_question_accents_revert_focuses_nothing_and_keeps_its_keys() {
    use craft_ui::dialog::RevertAnswerLook;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = running(&host);
    fixture.root_value(RevertAnswerLook::Accent);
    host.borrow_mut().open(HostedUnsavedChangesDialog::new(UnsavedChangesDialog::new(CloseScope::Revert, "poster.psd")));
    fixture.idle(6);
    let seen: Vec<craft_theme::Variant> =
        fixture.styles_of(std::any::type_name::<craft_ui::buttons::Button<'static>>()).iter().map(|style| style.variant).collect();
    assert!(seen.contains(&craft_theme::Variant::PRIMARY), "Revert is the accented answer: {seen:?}");
    assert!(!seen.contains(&craft_theme::Variant::DANGER), "no button is in the danger look: {seen:?}");
    let (cancel, revert) = (fixture.by_label("Cancel").expect("Cancel shows"), fixture.by_label("Revert").expect("Revert shows"));
    let focused = fixture.tree().focused_key();
    assert!(focused != cancel.node && focused != revert.node, "no button has the focus first");
    fixture.key(egui::Key::Enter, Modifiers::NONE).idle(4);
    assert_eq!(unsaved_answer(&host), None, "Enter answers nothing");
    assert!(host.borrow().is_open::<HostedUnsavedChangesDialog>(), "Enter leaves the question open");
    fixture.key(egui::Key::Escape, Modifiers::NONE).idle(4);
    assert_eq!(unsaved_answer(&host), Some(CloseAnswer::Cancel), "Escape answers Cancel");

    host.borrow_mut().open(HostedUnsavedChangesDialog::new(UnsavedChangesDialog::new(CloseScope::Revert, "poster.psd")));
    fixture.idle(6);
    let revert = fixture.by_label("Revert").expect("Revert shows again");
    fixture.click(&revert).idle(4);
    assert_eq!(unsaved_answer(&host), Some(CloseAnswer::DontSave), "Revert answers Don't Save");
}

/// The unsaved-changes dialog exposes Role::ALERT_DIALOG, with its title as its accessible name and its consequence
/// message and save-failure reason in its AccessKit description.
#[trial]
fn the_unsaved_dialog_exposes_alert_dialog_role_and_folds_reason_into_description() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));

    // 1. Without reason: Role::ALERT_DIALOG, label is "Unsaved changes", description contains the closing question.
    host.borrow_mut().open(HostedUnsavedChangesDialog::new(UnsavedChangesDialog::new(CloseScope::Close, "poster.psd")));
    fixture.idle(6);
    let dialogs = fixture.by_role(Role::ALERT_DIALOG);
    assert_eq!(dialogs.len(), 1, "the unsaved changes dialog exposes Role::ALERT_DIALOG");
    let dialog = dialogs[0];
    assert_eq!(fixture.tree().name_of(dialog.node), Some("Unsaved changes"), "accessible name is the dialog title");
    let desc_without_reason = fixture.tree().description_of(dialog.node).expect("dialog has an accessible description").to_owned();
    assert!(desc_without_reason.contains("poster.psd"), "description mentions the document name: {desc_without_reason}");
    assert!(desc_without_reason.contains("before closing"), "description conveys closing consequence: {desc_without_reason}");

    // Cancel to close
    assert!(host.borrow_mut().cancel::<HostedUnsavedChangesDialog>(fixture.ctx()));
    fixture.idle(4);

    // 2. With reason: Role::ALERT_DIALOG, description contains both the closing question and the save-failure reason.
    let reason_text = "Disk full or permission denied";
    host.borrow_mut().open(HostedUnsavedChangesDialog::new(UnsavedChangesDialog::new(CloseScope::Close, "poster.psd").reason(reason_text)));
    fixture.idle(6);
    let dialogs = fixture.by_role(Role::ALERT_DIALOG);
    assert_eq!(dialogs.len(), 1, "reopened unsaved dialog with reason exposes Role::ALERT_DIALOG");
    let dialog = dialogs[0];
    assert_eq!(fixture.tree().name_of(dialog.node), Some("Unsaved changes"));
    let desc_with_reason = fixture.tree().description_of(dialog.node).expect("dialog has an accessible description");
    assert!(desc_with_reason.contains("poster.psd"), "description mentions document name: {desc_with_reason}");
    assert!(desc_with_reason.contains(reason_text), "description includes save failure reason: {desc_with_reason}");
    assert_eq!(desc_with_reason, format!("{desc_without_reason} {reason_text}"));
}

/// Apply, an auxiliary action, stands after Cancel on Windows; the Alternate role does not move it.
#[trial]
fn windows_puts_an_auxiliary_apply_after_cancel() {
    let mut fixture = Fixture::new(|ui| {
        let mut open = true;
        Dialog::new("Options")
            .opened(Bind::bound(&mut open))
            .buttons([
                FooterButton::new("OK", DialogRole::Accept),
                FooterButton::new("Apply", DialogRole::Other).stays_open(true),
                FooterButton::new("Cancel", DialogRole::Cancel),
            ])
            .show(ui, |_, _| {});
    });
    fixture.os(Os::Windows);
    fixture.idle(30);
    let left = |name: &str| fixture.by_label(name).expect("the button shows").rect.left();
    assert!(left("OK") < left("Cancel") && left("Cancel") < left("Apply"), "OK, Cancel, Apply from the start edge");
}

/// A destructive proceed is a committing button: Windows puts it first, before Cancel; macOS keeps Cancel nearer the
/// end edge than Delete.
#[trial]
fn a_delete_prompt_reads_delete_then_cancel_on_windows() {
    for os in [Os::Windows, Os::Mac] {
        let mut fixture = Fixture::new(|ui| {
            let mut open = true;
            Dialog::new("Delete Layer")
                .opened(Bind::bound(&mut open))
                .buttons([FooterButton::new("Cancel", DialogRole::Cancel), FooterButton::new("Delete", DialogRole::Destructive)])
                .show(ui, |_, _| {});
        });
        fixture.os(os);
        fixture.idle(30);
        let left = |name: &str| fixture.by_label(name).expect("the button shows").rect.left();
        assert!(left("Delete") < left("Cancel"), "{os:?}: Delete, then Cancel, from the start edge");
    }
}

/// Each open of a dialog has its own serial, kept while it stays open, though its id is the same at every open: a
/// reopened dialog is told apart from the one cancelled before it.
#[trial]
fn each_open_of_a_dialog_has_its_own_serial() {
    let mut frames = Frames::new();
    let mut host = DialogHost::new();
    let id = host.open(Probe::<1>::new("picker"));
    let first = host.open_serial(id).expect("an open dialog has a serial");
    run(&mut host, &mut frames);
    assert_eq!(host.open_serial(id), Some(first), "the serial stays while the dialog is open");
    assert!(host.cancel_by_id(&frames.ctx, id));
    assert_eq!(host.open_serial(id), None, "a closed dialog has none");
    let again = host.open(Probe::<1>::new("picker"));
    assert_eq!(again, id, "the reopened dialog has the same id");
    assert_ne!(host.open_serial(id), Some(first), "the reopened dialog has a serial of its own");
}

#[trial]
fn a_queued_close_does_not_cancel_a_replacement_opening() {
    let mut frames = Frames::new();
    let mut host = DialogHost::new();
    let id = host.open(Probe::<1>::new("picker"));
    host.close_by_id(id);
    assert_eq!(host.open(Probe::<1>::new("picker")), id);
    let replacement = host.open_serial(id).unwrap();

    run(&mut host, &mut frames);
    assert_eq!(host.open_serial(id), Some(replacement));

    host.close_by_id(id);
    run(&mut host, &mut frames);
    assert_eq!(host.open_serial(id), None);
    assert_eq!(host.take_by_open_serial::<Probe<1>>(replacement), Some(DialogResult::Cancel));
}

#[trial]
fn results_belong_to_the_opening_that_reported_them() {
    let frames = Frames::new();
    let mut host = DialogHost::new();
    let id = host.open(Probe::<1>::new("picker"));
    let first = host.open_serial(id).unwrap();
    assert_eq!(host.open(Probe::<1>::new("picker")), id);
    let second = host.open_serial(id).unwrap();
    assert_ne!(first, second);
    assert_eq!(host.take_by_open_serial::<Probe<1>>(second), None);
    assert_eq!(host.take_by_open_serial::<Probe<1>>(first), Some(DialogResult::Cancel));

    assert!(host.confirm_by_id(&frames.ctx, id));
    assert_eq!(host.take_by_open_serial::<Probe<1>>(first), None);
    assert_eq!(host.take_by_open_serial::<Probe<2>>(second), None);
    assert_eq!(host.take_by_open_serial::<Probe<1>>(second), Some(DialogResult::Ok(1)));
    assert_eq!(host.take::<Probe<1>>(), None);
}

#[trial]
fn a_new_opening_supersedes_an_unclaimed_result_at_the_same_id() {
    let frames = Frames::new();
    let mut host = DialogHost::new();
    let id = host.open(Probe::<1>::new("picker"));
    let first = host.open_serial(id).unwrap();
    assert!(host.confirm_by_id(&frames.ctx, id));
    assert_eq!(host.open(Probe::<1>::new("picker")), id);
    let second = host.open_serial(id).unwrap();
    assert_eq!(host.take_by_open_serial::<Probe<1>>(first), None);

    assert!(host.cancel_by_id(&frames.ctx, id));
    assert_eq!(host.take_by_id::<Probe<1>>(id), Some(DialogResult::Cancel));
    assert_eq!(host.take_by_open_serial::<Probe<1>>(second), None);
}

#[trial]
fn a_result_keeps_its_opening_serial_if_the_instance_changes() {
    let frames = Frames::new();
    let mut host = DialogHost::new();
    let id = host.open(Probe::<1>::new("picker"));
    let serial = host.open_serial(id).unwrap();
    host.get_mut_by_id::<Probe<1>>(id).unwrap().instance = Some(dialog_id("instance"));
    assert_eq!(host.open_serial(id), Some(serial));

    assert!(host.confirm_by_id(&frames.ctx, id));
    assert_eq!(host.take_by_open_serial::<Probe<1>>(serial), Some(DialogResult::Ok(1)));
}

#[trial]
fn open_serial_reports_the_latest_opening_when_dialog_types_share_an_id() {
    let frames = Frames::new();
    let mut host = DialogHost::new();
    let id = host.open(Probe::<1>::new("picker"));
    let first = host.open_serial(id).unwrap();
    assert_eq!(host.open(Probe::<2>::new("picker")), id);
    let second = host.open_serial(id).unwrap();
    assert_ne!(first, second);
    assert_eq!(host.open_serial_by_id::<Probe<1>>(id), Some(first));
    assert_eq!(host.open_serial_by_id::<Probe<2>>(id), Some(second));
    assert_eq!(host.open_serial_by_id::<Probe<3>>(id), None);
    assert!(host.get_by_id::<Probe<1>>(id).is_some());
    host.get_mut_by_id::<Probe<2>>(id).unwrap().shows = 5;
    assert_eq!(host.get_by_id::<Probe<2>>(id).unwrap().shows, 5);

    assert!(host.confirm::<Probe<2>>(&frames.ctx));
    assert_eq!(host.take_by_open_serial::<Probe<2>>(second), Some(DialogResult::Ok(2)));
}

#[trial]
fn a_live_opening_can_be_mutated_independently_of_the_first_dialog_with_its_id() {
    let mut host = DialogHost::new();
    let mut first = Probe::<1>::new("picker");
    first.instance = Some(dialog_id("first instance"));
    let id = host.open(first);
    let first = host.open_serial_by_id::<Probe<1>>(id).unwrap();
    let mut second = Probe::<1>::new("picker");
    second.instance = Some(dialog_id("second instance"));
    assert_eq!(host.open(second), id);
    let second = host.open_serial_by_id::<Probe<1>>(id).unwrap();
    assert_ne!(first, second);

    host.get_mut_by_open_serial::<Probe<1>>(second).unwrap().shows = 5;
    assert_eq!(host.get_by_id::<Probe<1>>(id).unwrap().shows, 0);
    assert_eq!(host.get_by_open_serial::<Probe<1>>(first).unwrap().shows, 0);
    assert_eq!(host.get_by_open_serial::<Probe<1>>(second).unwrap().shows, 5);
    assert!(host.get_mut_by_open_serial::<Probe<2>>(second).is_none());
}

/// The commands an Undo fired that a focused, unedited name field had nothing to do for, the field in a modal dialog
/// or in the window.
fn undo_with_nothing_to_undo(modal: bool) -> Vec<String> {
    let mut name = String::new();
    let mut fixture = Fixture::new(move |ui| {
        if modal {
            Dialog::new("Rename").show(ui, |ui, _| {
                TextField::new("Name", Bind::bound(&mut name)).show(ui);
            });
        } else {
            TextField::new("Name", Bind::bound(&mut name)).show(ui);
        }
    });
    fixture.settle();
    if !modal {
        let field = fixture.by_label("Name").expect("the field shows");
        fixture.click(&field).settle();
    }
    take_output(fixture.ctx());
    fixture.key(egui::Key::Z, Modifiers::COMMAND).settle();
    take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.command.id).collect()
}

/// An Undo a focused text field has nothing to do for runs the window's Undo (11.3), but not past a modal dialog the
/// field is in: the modal rule holds for it as for the key itself, so the document under the dialog stays.
#[trial]
fn an_undo_a_dialogs_field_leaves_runs_no_command_under_the_dialog() {
    assert_eq!(undo_with_nothing_to_undo(false), [EditCommands::Undo.id()], "in the window, the field's leftover Undo is the app's");
    assert!(undo_with_nothing_to_undo(true).is_empty(), "under the dialog it reaches no command");
}

/// A Select All with the focus in a modeless tool window reaches the instance inside the window that declares it (an
/// editor window's own Select All), not the document behind the window.
#[trial]
fn a_modeless_windows_own_instance_takes_select_all_from_its_focus() {
    let taken = Rc::new(Cell::new(0));
    let seen = Rc::clone(&taken);
    let mut fixture = Fixture::new(move |ui| {
        Dialog::new("Editor").modeless().show(ui, |ui, body| {
            body.publish(EditCommands::SelectAll, CommandState::new());
            while let Some((command, _)) = body.take_command::<EditCommands>() {
                if matches!(command, EditCommands::SelectAll) {
                    seen.set(seen.get() + 1);
                }
            }
            Button::new("Play").show(ui);
        });
    });
    fixture.settle();
    let play = fixture.by_label("Play").expect("the button shows");
    fixture.click(&play).settle();
    take_output(fixture.ctx());
    fixture.key(egui::Key::A, Modifiers::COMMAND).settle();
    assert_eq!(taken.get(), 1, "the window's own instance takes the Select All");
}

/// A prompt can carry an icon beside its message and a muted note under it: the message starts after the icon, the
/// note under it at the content's start.
#[trial]
fn a_prompt_shows_an_icon_beside_its_message_and_a_note_under_it() {
    let mut fixture = Fixture::new(|ui| {
        let _ = StandardPrompt::custom("Open this link?")
            .icon(craft_behavior::IconId::new("info"))
            .note("Links can lead to unsafe sites.")
            .button(craft_ui::dialog::PromptChoice::Proceed, "Open")
            .button(craft_ui::dialog::PromptChoice::Cancel, "Cancel")
            .show(ui);
    });
    fixture.settle();
    let at = |text: &str| fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect).unwrap_or(Rect::NOTHING);
    let (message, note) = (at("Open this link?"), at("Links can lead to unsafe sites."));
    assert!(message.is_positive() && note.is_positive(), "both texts are painted: {message:?} {note:?}");
    assert!(message.left() > note.left() + 8.0, "the message starts after the icon: {message:?} vs {note:?}");
    assert!(note.top() > message.bottom() - 1.0, "the note is under the message");
}

/// A row that fills the dialog's width and spreads its children (a count at the start, a Remove button at the end)
/// puts them apart, the last at the row's end edge, not on top of each other.
#[trial]
fn a_space_between_row_in_a_dialog_keeps_its_children_apart_at_both_edges() {
    use craft_ui::buttons::Button;
    use craft_ui::display::Text;
    use craft_ui::layout::RowAlign;
    use craft_ui::layout_components::Row;
    let mut fixture = Fixture::new(|ui| {
        let mut open = true;
        Dialog::new("Hidden").opened(Bind::bound(&mut open)).show(ui, |ui, _| {
            Row::new().fill_width().align(RowAlign::SpaceBetween).show(ui, |ui, _| {
                Text::new("3 hidden items").show(ui);
                Button::new("Remove").show(ui);
            });
            Text::new("A longer paragraph of text that makes the dialog about as wide as production's does.").show(ui);
        });
    });
    fixture.room(vec2(900.0, 600.0));
    fixture.settle();
    let remove = fixture.by_label("Remove").expect("the button is shown").rect;
    let count = fixture.texts().iter().find(|run| run.text.contains("3 hidden")).map(|run| run.rect).expect("the count is painted");
    assert!(count.max.x < remove.min.x, "the children do not overlap: {count:?} {remove:?}");
    let dialog = fixture.by_role(craft_ui::contract::Role::DIALOG).first().map(|d| d.rect).expect("the dialog is shown");
    assert!(dialog.max.x - remove.max.x < 40.0, "Remove sits at the row's end edge: {remove:?} in {dialog:?}");
}

/// The variants of the buttons a prompt's footer shows, with the app's `DialogButtonLook` when `look` names one.
fn footer_variants(look: Option<craft_ui::sections::DialogButtonLook>) -> Vec<craft_theme::Variant> {
    let mut fixture = Fixture::new(|ui| {
        let _ = StandardPrompt::custom("Close?")
            .button(craft_ui::dialog::PromptChoice::Proceed, "Save")
            .button(craft_ui::dialog::PromptChoice::Alternate, "Don't Save")
            .button(craft_ui::dialog::PromptChoice::Cancel, "Cancel")
            .show(ui);
    });
    if let Some(look) = look {
        fixture.root_value(look);
    }
    fixture.settle();
    fixture.styles_of(std::any::type_name::<craft_ui::buttons::Button<'static>>()).iter().map(|style| style.variant).collect()
}

/// Upstream's footer by default: Cancel and the Alternate answer are outlined (secondary) buttons beside the accented
/// answer; no button is a ghost.
#[trial]
fn a_footer_cancel_is_an_outlined_button_by_default() {
    use craft_theme::Variant;
    let seen = footer_variants(None);
    assert!(seen.contains(&Variant::SECONDARY), "Cancel and Don't Save are outlined: {seen:?}");
    assert!(!seen.contains(&Variant::GHOST), "no ghost button in the footer: {seen:?}");
}

/// Production's dialogs (`DialogButtonLook::Quiet`) show Cancel and Don't Save as plain text beside the accented
/// answer: ghost buttons, not outlined ones.
#[trial]
fn a_footer_cancel_is_a_ghost_button_beside_the_accent_answer() {
    use craft_theme::Variant;
    let seen = footer_variants(Some(craft_ui::sections::DialogButtonLook::Quiet));
    assert!(seen.contains(&Variant::GHOST), "Cancel is a ghost button: {seen:?}");
    assert!(seen.contains(&Variant::PRIMARY), "Save is the accented button: {seen:?}");
    assert!(!seen.contains(&Variant::SECONDARY), "no outlined button in the footer: {seen:?}");
}

/// VectorCraft's dialogs (`DialogButtonLook::Filled`) show Cancel and Don't Save as filled neutral tiles beside the
/// accented answer, not as outlines.
#[trial]
fn a_footer_cancel_is_a_filled_button_beside_the_accent_answer() {
    use craft_theme::Variant;
    let seen = footer_variants(Some(craft_ui::sections::DialogButtonLook::Filled));
    assert!(seen.contains(&craft_ui::buttons::FILLED), "Cancel is a filled button: {seen:?}");
    assert!(seen.contains(&Variant::PRIMARY), "Save is the accented button: {seen:?}");
    assert!(!seen.contains(&Variant::SECONDARY), "no outlined button in the footer: {seen:?}");
}

#[trial]
fn a_standard_prompt_can_preserve_its_button_order_without_moving_its_default() {
    let wanted = ["Apply", "Cancel", "Continue Without Applying"];
    for look in [None, Some(craft_ui::sections::DialogFooterLook::Start), Some(craft_ui::sections::DialogFooterLook::End)] {
        for os in [Os::Windows, Os::Linux, Os::Mac] {
            let answer = Rc::new(Cell::new(None));
            let received = Rc::clone(&answer);
            let mut fixture = Fixture::new(move |ui| {
                let output = StandardPrompt::custom("Apply the pending change?")
                    .button(PromptChoice::Proceed, wanted[0])
                    .button(PromptChoice::Cancel, wanted[1])
                    .button(PromptChoice::Alternate, wanted[2])
                    .alternate_role(DialogRole::Other)
                    .preserve_button_order(true)
                    .show(ui);
                if let Some(output) = output.answer {
                    received.set(Some(output.choice));
                }
            });
            fixture.os(os).room(vec2(900.0, 600.0));
            if let Some(look) = look {
                fixture.root_value(look);
            }
            fixture.settle();
            assert_eq!(left_to_right(&fixture, &wanted), wanted, "{os:?} {look:?}: the declared order");
            assert_eq!(fixture.tree().focused_key(), fixture.by_label(wanted[0]).unwrap().node, "{os:?} {look:?}: Apply has default focus");
            fixture.key(egui::Key::Enter, Modifiers::NONE).idle(4);
            assert_eq!(answer.get(), Some(PromptChoice::Proceed), "{os:?} {look:?}: Enter still applies");
        }
    }
}

/// A prompt that keeps its button order still answers Cancel to Escape, and in a window too narrow for one row its
/// wrapped buttons read in the declared order, line by line.
#[trial]
fn a_prompt_that_keeps_its_button_order_cancels_on_escape_and_wraps_in_order() {
    let wanted = ["Apply", "Cancel", "Continue Without Applying"];
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let answer = Rc::new(Cell::new(None));
        let received = Rc::clone(&answer);
        let mut fixture = Fixture::new(move |ui| {
            let output = StandardPrompt::custom("Apply the pending change?")
                .button(PromptChoice::Proceed, wanted[0])
                .button(PromptChoice::Cancel, wanted[1])
                .button(PromptChoice::Alternate, wanted[2])
                .alternate_role(DialogRole::Other)
                .preserve_button_order(true)
                .show(ui);
            if let Some(output) = output.answer {
                received.set(Some(output.choice));
            }
        });
        fixture.os(os).window(vec2(360.0, 600.0)).settle();
        let mut shown = wanted.map(|name| (fixture.by_label(name).expect("the button shows").rect, name));
        shown.sort_by(|(a, _), (b, _)| a.top().total_cmp(&b.top()).then(a.left().total_cmp(&b.left())));
        assert!(shown[2].0.top() >= shown[0].0.bottom(), "{os:?}: the buttons take more than one line: {shown:?}");
        assert_eq!(shown.map(|(_, name)| name), wanted, "{os:?}: the declared order, line by line");
        fixture.key(egui::Key::Escape, Modifiers::NONE).idle(4);
        assert_eq!(answer.get(), Some(PromptChoice::Cancel), "{os:?}: Escape still cancels");
    }
}

/// The left edges of a Save anyway / Save as… / Cancel prompt's buttons on Linux, with the Alternate's role set to
/// `role` when it names one.
fn alternate_edges(role: Option<DialogRole>) -> (f32, f32, f32) {
    let mut fixture = Fixture::new(move |ui| {
        let prompt = StandardPrompt::custom("Changed on disk")
            .button(craft_ui::dialog::PromptChoice::Proceed, "Save anyway")
            .button(craft_ui::dialog::PromptChoice::Alternate, "Save as…")
            .button(craft_ui::dialog::PromptChoice::Cancel, "Cancel");
        let prompt = match role {
            Some(role) => prompt.alternate_role(role),
            None => prompt,
        };
        let _ = prompt.show(ui);
    });
    fixture.os(Os::Linux);
    fixture.settle();
    let left = |name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("{name} button")).rect.left();
    (left("Save as…"), left("Cancel"), left("Save anyway"))
}

/// By default a prompt's Alternate answer is upstream's Alternate role: it closes the question, so it stands first off
/// Windows ("Save as…, Cancel, Save anyway").
#[trial]
fn a_prompts_alternate_answer_stands_first_by_default() {
    let (alternate, cancel, accept) = alternate_edges(None);
    assert!(alternate < cancel && cancel < accept, "Save as…, Cancel, Save anyway: {alternate} {cancel} {accept}");
}

/// With `alternate_role(DialogRole::Alternative)` (production's order) the Alternate answer is a second way to answer,
/// between Cancel and the accepting button ("Cancel, Save as…, Save anyway").
#[trial]
fn a_prompts_alternative_answer_stands_between_cancel_and_accept() {
    let (alternate, cancel, accept) = alternate_edges(Some(DialogRole::Alternative));
    assert!(cancel < alternate && alternate < accept, "Cancel, Save as…, Save anyway: {cancel} {alternate} {accept}");
}

/// A dialog's title row carries a close x; an app whose dialogs end with their buttons (production's) turns it off
/// once with `dialog::set_close_button`, and no dialog of the app shows it.
#[trial]
fn an_app_can_take_the_close_x_off_every_dialog() {
    let off = Rc::new(Cell::new(false));
    let flag = Rc::clone(&off);
    let mut fixture = Fixture::new(move |ui| {
        craft_ui::dialog::set_close_button(ui.ctx(), !flag.get());
        let _ = Dialog::new("Plain").buttons([FooterButton::new("OK", DialogRole::Accept)]).show(ui, |_, _| {});
    });
    fixture.idle(4);
    assert!(fixture.by_label("Close").is_some(), "the close x is there by default");
    off.set(true);
    fixture.idle(4);
    assert!(fixture.by_label("Close").is_none(), "the close x is gone once the app turned it off");
    assert!(fixture.by_label("OK").is_some(), "the dialog still has its buttons");
}

/// The look of a dialog's close x: a standard-size icon button, bare by default and outlined under
/// `DialogCloseLook::Framed`, a square either way.
#[trial]
fn a_dialogs_close_x_is_bare_unless_the_app_frames_it() {
    use craft_theme::{ControlSize, Variant};
    for (look, framed) in [(None, false), (Some(craft_ui::dialog::DialogCloseLook::Framed), true)] {
        let mut fixture = Fixture::new(|ui| {
            let _ = Dialog::new("Plain").buttons([FooterButton::new("OK", DialogRole::Accept)]).show(ui, |_, _| {});
        });
        if let Some(look) = look {
            fixture.root_value(look);
        }
        fixture.idle(4);
        let close = fixture.by_label("Close").expect("the close x").rect;
        assert!((close.width() - close.height()).abs() < 0.5, "the close x is square: {close:?}");
        let styles = fixture.styles_of(std::any::type_name::<craft_ui::buttons::IconButton<'static>>());
        let close_style = styles.iter().find(|style| style.size == ControlSize::Md).expect("the close x is a standard-size icon button");
        assert_eq!(close_style.variant == Variant::SECONDARY, framed, "{look:?}: the close x is outlined only when the app frames it");
    }
}

/// A dialog's close x stands in the corner: no farther from the dialog's top edge than from its end edge, on the middle
/// of the title's capitals, in a dialog, a prompt, a dialog under the title band and a framed close x, whose outline
/// shows whole inside the clip it is painted under.
#[trial]
fn a_dialogs_close_x_stands_in_the_corner_on_the_title_capitals() {
    use craft_ui::dialog::{DialogCloseLook, DialogHeaderLook, Prompt};
    // The title in capitals only, so its ink spans exactly its capitals.
    const TITLE: &str = "GRID";
    for case in ["dialog", "prompt", "band", "framed"] {
        let mut fixture = Fixture::new(move |ui| {
            let mut open = true;
            if case == "prompt" {
                let _ = Prompt::new(TITLE, "Snap to grid?")
                    .answers([FooterButton::new("OK", DialogRole::Accept)])
                    .opened(Bind::bound(&mut open))
                    .show(ui);
            } else {
                Dialog::new(TITLE).opened(Bind::bound(&mut open)).buttons([FooterButton::new("OK", DialogRole::Accept)]).show(ui, |ui, _| {
                    Text::new("Snap to grid").show(ui);
                });
            }
        });
        match case {
            "band" => fixture.root_value(DialogHeaderLook::Band),
            "framed" => fixture.root_value(DialogCloseLook::Framed),
            _ => &mut fixture,
        };
        fixture.settle().record_paint();
        fixture.frame(Vec::new());
        let dialog = fixture.by_role(craft_ui::contract::Role::DIALOG).first().map(|d| d.rect).expect("the dialog is shown");
        let close = fixture.by_label("Close").expect("the close x").rect;
        // The x's glyph is centered in its square part, so the part's gaps to the edges are the glyph's less one inset.
        let (top_gap, end_gap) = (close.top() - dialog.top(), dialog.right() - close.right());
        assert!(top_gap >= 0.0 && end_gap >= 0.0, "{case}: the x lies inside the dialog: {top_gap} {end_gap}");
        assert!(top_gap <= end_gap + 0.01, "{case}: the x stands no farther from the top edge than from the end edge: {top_gap} {end_gap}");
        let mut painted = Vec::new();
        for clipped in fixture.take_paint().map(|paint| paint.shapes).unwrap_or_default() {
            flatten(clipped.clip_rect, clipped.shape, &mut painted);
        }
        let capitals = painted
            .iter()
            .find_map(|(_, shape)| match shape {
                egui::Shape::Text(text) if text.galley.text() == TITLE => Some(text.galley.mesh_bounds.translate(text.pos.to_vec2())),
                _ => None,
            })
            .expect("the title is painted");
        assert!((close.center().y - capitals.center().y).abs() < 0.5, "{case}: the x stands on the capitals' middle: {close:?} {capitals:?}");
        if case == "framed" {
            let (clip, outline) = painted
                .iter()
                .find_map(|(clip, shape)| match shape {
                    egui::Shape::Rect(rect) if rect.stroke.width > 0.0 && close.expand(1.0).contains_rect(rect.rect) => {
                        Some((*clip, rect.visual_bounding_rect()))
                    }
                    _ => None,
                })
                .expect("the framed x's outline is painted");
            assert!(clip.contains_rect(outline), "the framed x's outline shows whole: {outline:?} under the clip {clip:?}");
        }
    }
}

/// Under `DialogHeaderLook::Band` the title band reaches down to the header's rule, across the room the header keeps
/// under its row, so no unfilled strip shows between the band and the rule.
#[trial]
fn a_dialogs_title_band_reaches_its_rule() {
    use craft_ui::dialog::DialogHeaderLook;
    let mut fixture = Fixture::new(|ui| {
        let mut open = true;
        Dialog::new("Grid").opened(Bind::bound(&mut open)).buttons([FooterButton::new("OK", DialogRole::Accept)]).show(ui, |ui, _| {
            Text::new("Snap to grid").show(ui);
        });
    });
    fixture.root_value(DialogHeaderLook::Band);
    fixture.settle().record_paint();
    fixture.frame(Vec::new());
    let dialog = fixture.by_role(craft_ui::contract::Role::DIALOG).first().map(|d| d.rect).expect("the dialog is shown");
    let title = fixture.by_role(craft_ui::contract::Role::HEADING).first().map(|d| d.rect).expect("the title is shown");
    let body = fixture.by_label("Snap to grid").expect("the body text").rect;
    let mut painted = Vec::new();
    for clipped in fixture.take_paint().map(|paint| paint.shapes).unwrap_or_default() {
        flatten(clipped.clip_rect, clipped.shape, &mut painted);
    }
    let between = |rect: Rect| rect.bottom() > title.bottom() - 0.5 && rect.bottom() < body.top();
    let band = painted
        .iter()
        .find_map(|(_, shape)| match shape {
            egui::Shape::Rect(rect) if rect.fill.a() > 0 && rect.rect.width() >= dialog.width() / 2.0 && between(rect.rect) => Some(rect.rect),
            _ => None,
        })
        .expect("the title band is painted");
    let rule = painted
        .iter()
        .map(|(_, shape)| shape.visual_bounding_rect())
        .filter(|rect| rect.is_positive() && rect.height() <= 2.5 && rect.width() >= title.width() / 2.0 && rect.top() >= title.bottom() - 0.5)
        .filter(|rect| rect.bottom() < body.top())
        .min_by(|a, b| a.top().total_cmp(&b.top()))
        .expect("the header's rule is painted");
    assert!(band.bottom() >= rule.top() - 0.5, "the band reaches the rule: band {band:?}, rule {rule:?}");
    assert!(band.bottom() <= rule.bottom() + 0.5, "the band ends at the rule: band {band:?}, rule {rule:?}");
}

#[trial]
fn a_message_padded_dialog_band_ends_at_its_rule() {
    use craft_ui::contract::Pad;
    use craft_ui::dialog::{DialogFrame, DialogHeaderLook};
    let mut sizes = craft_theme::AppSizes::default();
    sizes.all.insert("space.pad.message_x".to_owned(), craft_theme::SizeValue::Number(28.0));
    sizes.all.insert("space.pad.message_y".to_owned(), craft_theme::SizeValue::Number(24.0));
    let mut root = craft_ui::runtime::env::RootEnv::default();
    root.sizes = Arc::new(sizes);
    let mut fixture = Fixture::new(|ui| {
        DialogFrame::new("Grid").pad(Pad::Message).show(ui, |ui, _| {
            Text::new("Snap to grid").show(ui);
        });
    });
    fixture.root(root).root_value(DialogHeaderLook::Band);
    fixture.settle().record_paint();
    fixture.frame(Vec::new());
    let title = fixture.by_role(Role::HEADING).first().map(|node| node.rect).expect("the title is shown");
    let body = fixture.by_label("Snap to grid").expect("the body text").rect;
    let mut painted = Vec::new();
    for clipped in fixture.take_paint().map(|paint| paint.shapes).unwrap_or_default() {
        flatten(clipped.clip_rect, clipped.shape, &mut painted);
    }
    let band = painted
        .iter()
        .find_map(|(_, shape)| match shape {
            egui::Shape::Rect(rect)
                if rect.fill.a() > 0 && rect.rect.top() < title.top() && rect.rect.bottom() > title.bottom() && rect.rect.bottom() < body.top() =>
            {
                Some(rect.rect)
            }
            _ => None,
        })
        .expect("the title band is painted");
    let rule = painted
        .iter()
        .map(|(_, shape)| shape.visual_bounding_rect())
        .filter(|rect| rect.is_positive() && rect.height() <= 2.5 && rect.width() >= title.width() / 2.0 && rect.top() >= title.bottom() - 0.5)
        .filter(|rect| rect.bottom() < body.top())
        .min_by(|a, b| a.top().total_cmp(&b.top()))
        .expect("the header rule is painted");
    assert!(band.bottom() >= rule.top() - 0.5 && band.bottom() <= rule.bottom() + 0.5, "the band {band:?} ends at the rule {rule:?}");
}

/// The rows of the dialog [`short_screen`] shows.
const SHORT_ROWS: [&str; 6] = ["Row 1", "Row 2", "Row 3", "Row 4", "Row 5", "Row 6"];

/// What the dialog [`short_screen`] shows paints.
struct ShortScreen {
    /// The texts painted whole inside their clip and the window.
    seen: Vec<String>,
    /// The gap from the dialog's top edge to its title.
    gap: f32,
    /// The band behind the title, when one is painted.
    band: Option<Rect>,
    /// The header's rule.
    rule: Option<Rect>,
    /// The body's view: the clip its content shows under.
    view: Option<Rect>,
    /// The OK button.
    ok: Option<Rect>,
}

/// [`SHORT_ROWS`] as the items of a list.
struct ShortRows;

impl craft_behavior::DisplayOrder<usize> for ShortRows {
    fn len(&self) -> usize {
        SHORT_ROWS.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }
}

impl craft_behavior::ItemSource<usize> for ShortRows {}

/// What a dialog titled "Grid" with [`SHORT_ROWS`] in its body and an OK button paints in a window `height` points
/// high, under the app's header `look`: the rows as lines of text in the dialog's own scroll, or with `list` as a list
/// that scrolls itself as the dialog's collection body.
fn short_screen(height: f32, list: bool, look: Option<craft_ui::dialog::DialogHeaderLook>) -> ShortScreen {
    use craft_ui::contract::ShowCollection as _;
    let clip = Rc::new(Cell::new(Rect::NOTHING));
    let seen_clip = Rc::clone(&clip);
    let mut fixture = Fixture::new(move |ui| {
        let mut open = true;
        let dialog = Dialog::new("Grid").opened(Bind::bound(&mut open)).buttons([FooterButton::new("OK", DialogRole::Accept)]);
        let dialog = if list { dialog.collection_body() } else { dialog };
        dialog.show(ui, |ui, _| {
            seen_clip.set(ui.clip_rect());
            if list {
                craft_ui::list::List::new("Rows").show_items(ui, &ShortRows, &mut |key, _| craft_ui::list::ListRow::new(SHORT_ROWS[*key]));
                return;
            }
            for row in SHORT_ROWS {
                Text::new(row).show(ui);
            }
        });
    });
    fixture.window(vec2(640.0, height));
    if let Some(look) = look {
        fixture.root_value(look);
    }
    fixture.settle().record_paint();
    fixture.frame(Vec::new());
    let window = Rect::from_min_size(Pos2::ZERO, vec2(640.0, height));
    let dialog = dialog_rect(&fixture).expect("the dialog is shown");
    let title = fixture.by_role(Role::HEADING).first().map(|node| node.rect).expect("the title is shown");
    let mut painted = Vec::new();
    for clipped in fixture.take_paint().map(|paint| paint.shapes).unwrap_or_default() {
        flatten(clipped.clip_rect, clipped.shape, &mut painted);
    }
    let seen = painted
        .iter()
        .filter_map(|(clip, shape)| match shape {
            egui::Shape::Text(text) => {
                let rect = text.visual_bounding_rect();
                clip.intersect(window).expand(0.5).contains_rect(rect).then(|| text.galley.text().to_owned())
            }
            _ => None,
        })
        .collect();
    let band = painted.iter().find_map(|(_, shape)| match shape {
        egui::Shape::Rect(rect)
            if rect.fill.a() > 0 && rect.rect.top() < title.top() && rect.rect.bottom() > title.bottom() && rect.rect.width() < dialog.width() =>
        {
            Some(rect.rect)
        }
        _ => None,
    });
    let rule = painted
        .iter()
        .map(|(_, shape)| shape.visual_bounding_rect())
        .filter(|rect| rect.is_positive() && rect.height() <= 2.5 && rect.width() >= title.width() / 2.0 && rect.top() >= title.bottom() - 0.5)
        .min_by(|a, b| a.top().total_cmp(&b.top()));
    let (view, ok) = (clip.get(), fixture.by_label("OK").map(|node| node.rect));
    ShortScreen { seen, gap: title.top() - dialog.top(), band, rule, view: view.is_positive().then_some(view), ok }
}

/// A dialog keeps its title row the whole padding off its top edge where the screen has room, and gives up half of it
/// on a screen too short for that room, a row of its body and its buttons: the buttons come into view on a shorter
/// screen, and a row of the body with them. The body's view then stops as far above the buttons as with the whole
/// room, and a band behind the title still ends at the rule. The same holds for a list that scrolls itself.
#[trial]
fn a_dialog_on_a_short_screen_gives_up_title_room_for_its_buttons_and_a_row() {
    let shows = |shown: &ShortScreen, text: &str| shown.seen.iter().any(|seen| seen == text);
    let to_ok = |shown: &ShortScreen| {
        let (view, ok) = (shown.view.expect("the body's view"), shown.ok.expect("the OK button"));
        ok.top() - view.bottom()
    };
    for list in [false, true] {
        let kind = if list { "list" } else { "text" };
        let tall = short_screen(600.0, list, None);
        for text in SHORT_ROWS.iter().chain(&["OK", "Grid"]) {
            assert!(shows(&tall, text), "{kind}: {text} shows on a tall screen: {:?}", tall.seen);
        }
        let (mut first_ok, mut first_row) = (None, None);
        for height in (40..=300).step_by(2).map(|height| height as f32) {
            let shown = short_screen(height, list, None);
            if first_ok.is_none() && shows(&shown, "OK") {
                first_ok = Some((height, shown.gap));
            }
            if shows(&shown, SHORT_ROWS[0]) {
                assert!(shows(&shown, "OK"), "{kind}: at {height} the buttons show with the first row: {:?}", shown.seen);
                first_row = Some((height, shown));
                break;
            }
        }
        let (ok_height, ok_gap) = first_ok.expect("the buttons come into view on some screen");
        let (row_height, row) = first_row.expect("a row comes into view on some screen");
        assert!(ok_gap < tall.gap - 0.5, "{kind}: at {ok_height} the title gives up room for the buttons: {ok_gap} against {}", tall.gap);
        assert!(row.gap < tall.gap - 0.5, "{kind}: at {row_height} the title gives up room for a row: {} against {}", row.gap, tall.gap);
        // A little taller, the title keeps its whole room while the body still scrolls.
        let whole = (row_height as usize..=600)
            .step_by(2)
            .map(|height| short_screen(height as f32, list, None))
            .find(|shown| shown.gap >= tall.gap - 0.5)
            .expect("the title keeps its whole room on some screen");
        assert!(!shows(&whole, SHORT_ROWS[SHORT_ROWS.len() - 1]), "{kind}: the body still scrolls with the whole room: {:?}", whole.seen);
        let (short, full) = (to_ok(&row), to_ok(&whole));
        assert!((short - full).abs() < 0.5, "{kind}: the body's view stops as far above the buttons: {short} against {full}");
        if !list {
            let band = short_screen(row_height, list, Some(craft_ui::dialog::DialogHeaderLook::Band));
            let (band, rule) = (band.band.expect("the title band is painted"), band.rule.expect("the header's rule is painted"));
            assert!(band.bottom() >= rule.top() - 0.5 && band.bottom() <= rule.bottom() + 0.5, "the band {band:?} ends at the rule {rule:?}");
        }
    }
}

/// Every shape `shape` holds, each with the clip it is painted under.
fn flatten(clip: Rect, shape: egui::Shape, out: &mut Vec<(Rect, egui::Shape)>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.into_iter().for_each(|shape| flatten(clip, shape, out)),
        shape => out.push((clip, shape)),
    }
}

/// The title of the hosted modal the nudge and popup trials open.
const NUDGED: &str = "Nudge probe";

/// The body text of that modal.
const NUDGED_BODY: &str = "Press beside this dialog.";

/// A hosted modal with a line of text and OK; while `above` is on, a popover opened from its body shows above it.
struct Nudged {
    above: Arc<AtomicBool>,
}

impl Nudged {
    fn new() -> Self {
        Nudged { above: Arc::new(AtomicBool::new(false)) }
    }
}

impl StackDialog for Nudged {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("nudged")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let above = Arc::clone(&self.above);
        let shown = Dialog::new(NUDGED).buttons([FooterButton::new("OK", DialogRole::Accept)]).show(ui, |ui, _| {
            Text::new(NUDGED_BODY).show(ui);
            let mut open = above.load(Ordering::Relaxed);
            kept_popover(ui, "Above options", &mut open, ABOVE);
            above.store(open, Ordering::Relaxed);
        });
        shown.output.closed.map(|_| DialogResult::Ok(()))
    }
}

/// The text inside the popover opened above the modal.
const ABOVE: &str = "Above the dialog";

/// The text inside the popover open beneath the modal.
const BENEATH: &str = "Beneath the dialog";

/// A popover bound to `open` that no press outside, focus move or Escape closes: only a close the runtime queues does.
fn kept_popover(ui: &mut Ui, label: &'static str, open: &mut bool, text: &'static str) {
    Popover::new(label, Bind::bound(open)).dismiss(Dismiss::new().outside(Outside::Keep)).escape(false).show(ui, |ui, _| {
        Text::new(text).show(ui);
    });
}

/// The rect of the open dialog in the latest frame; `None` while none shows.
fn dialog_rect(fixture: &Fixture) -> Option<Rect> {
    fixture.by_role(Role::DIALOG).first().map(|dialog| dialog.rect)
}

/// A pointer move to `at`, a press there and its release, each in a frame of its own; `during` runs after each frame.
fn press_at(fixture: &mut Fixture, at: Pos2, mut during: impl FnMut(&Fixture)) {
    for event in [pointer::moved(at), pointer::press(at), pointer::release(at)] {
        fixture.frame(vec![event]);
        during(fixture);
    }
}

/// The stroked rects the latest frame painted, with their strokes.
fn strokes(shapes: &[egui::Shape]) -> Vec<(Rect, egui::Stroke)> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.stroke.width > 0.0 => Some((rect.rect, rect.stroke)),
            _ => None,
        })
        .collect()
}

/// A hosted modal under full motion: a press inside does nothing; a press beside shakes it, also when the press frame
/// runs a second pass; a second press while it shakes does not start it over, so it is at rest by the end of the first
/// shake; and a dialog closed while it shakes opens again at rest. Under reduced motion the press flashes its edge and
/// the dialog never moves.
#[trial]
fn a_press_beside_a_modal_dialog_nudges_it_once_and_it_comes_to_rest() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let rerun = Rc::new(Cell::new(false));
    let (shown, again) = (Rc::clone(&host), Rc::clone(&rerun));
    let mut fixture = Fixture::new(move |ui| {
        shown.borrow_mut().run(ui);
        if again.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the press frame runs twice");
        }
    });
    fixture.motion(MotionMode::Full);
    host.borrow_mut().open(Nudged::new());
    fixture.settle().idle(12);
    let rest = dialog_rect(&fixture).expect("the modal shows");
    let beside = Pos2::new(4.0, 4.0);
    assert!(!rest.contains(beside), "the press point lies beside the dialog");

    // On the dialog's own padding, beside its text and buttons.
    let inside = Pos2::new(rest.left() + 2.0, rest.center().y);
    let mut moved = false;
    press_at(&mut fixture, inside, |fixture| moved |= dialog_rect(fixture) != Some(rest));
    for _ in 0..12 {
        fixture.frame(Vec::new());
        moved |= dialog_rect(&fixture) != Some(rest);
    }
    assert!(!moved, "a press inside the dialog does not nudge it");
    assert!(host.borrow().is_open::<Nudged>(), "the press inside left the dialog open");

    // The nudge starts in the press frame, which runs two passes; the press reaches only the first.
    fixture.frame(vec![pointer::moved(beside)]);
    rerun.set(true);
    fixture.frame(vec![pointer::press(beside)]);
    rerun.set(false);
    assert!(fixture.passes() > 1, "the press frame ran a second pass");
    fixture.frame(vec![pointer::release(beside)]);
    moved |= dialog_rect(&fixture) != Some(rest);
    // Frames two to four after the first press: a second press while the shake runs.
    press_at(&mut fixture, beside, |fixture| moved |= dialog_rect(fixture) != Some(rest));
    // Frames five to ten: the open motion's duration is nine frames, so the first shake is over by the tenth.
    for _ in 0..6 {
        fixture.frame(Vec::new());
        moved |= dialog_rect(&fixture) != Some(rest);
    }
    assert!(moved, "a press beside the dialog moves it");
    assert_eq!(dialog_rect(&fixture), Some(rest), "the dialog is back at rest when the first nudge ends");
    assert!(!fixture.repaint_requested(), "the second press did not start the nudge over");
    assert!(host.borrow().is_open::<Nudged>(), "the presses beside left the dialog open");

    // A dialog closed in the middle of a nudge opens again as one that never was nudged.
    let reopened = |fixture: &mut Fixture, nudge: bool| -> Vec<Option<Rect>> {
        if nudge {
            press_at(fixture, beside, |_| {});
        } else {
            fixture.idle(3);
        }
        assert!(host.borrow_mut().cancel::<Nudged>(fixture.ctx()), "the open dialog cancels");
        fixture.frame(Vec::new());
        host.borrow_mut().open(Nudged::new());
        (0..10).map(|_| dialog_rect(fixture.frame(Vec::new()))).collect()
    };
    let calm = reopened(&mut fixture, false);
    fixture.settle().idle(12);
    let after_nudge = reopened(&mut fixture, true);
    assert_eq!(after_nudge, calm, "a reopened dialog does not carry the nudge it closed in");

    // Reduced motion: two edge flashes over the dialog, which stays where it is.
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.motion(MotionMode::Reduced);
    host.borrow_mut().open(Nudged::new());
    fixture.settle().idle(12);
    let rest = dialog_rect(&fixture).expect("the modal shows");
    let calm = strokes(&fixture.frame_shapes());
    let mut moved = false;
    press_at(&mut fixture, beside, |fixture| moved |= dialog_rect(fixture) != Some(rest));
    let mut flashed = false;
    for _ in 0..10 {
        let painted = strokes(&fixture.frame_shapes());
        flashed |= painted.iter().any(|stroke| !calm.contains(stroke) && stroke.0.contains(rest.center()));
        moved |= dialog_rect(&fixture) != Some(rest);
    }
    assert!(flashed, "under reduced motion a press beside flashes the dialog's edge");
    assert!(!moved, "under reduced motion the dialog does not move");
    fixture.idle(4);
    let after = strokes(&fixture.frame_shapes());
    assert!(after.iter().all(|stroke| calm.contains(stroke)), "the flash is over once the nudge ends");
}

/// A popup open beneath a modal closes in the pass the modal first shows; a popup opened above the modal afterwards
/// stays open.
#[trial]
fn a_new_modal_closes_the_popups_beneath_it() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let beneath = Rc::new(Cell::new(true));
    let (shown, below) = (Rc::clone(&host), Rc::clone(&beneath));
    let mut fixture = Fixture::new(move |ui| {
        let mut open = below.get();
        kept_popover(ui, "Beneath options", &mut open, BENEATH);
        below.set(open);
        shown.borrow_mut().run(ui);
    });
    fixture.settle();
    assert!(beneath.get() && fixture.by_label(BENEATH).is_some(), "the popup beneath is open before the modal");

    let dialog = Nudged::new();
    let above = Arc::clone(&dialog.above);
    host.borrow_mut().open(dialog);
    // The modal's first pass queues the close; the popup's owner takes it in the pass after.
    fixture.frame(Vec::new());
    assert!(fixture.by_label(NUDGED_BODY).is_some(), "the modal shows in its first pass");
    fixture.idle(2);
    assert!(!beneath.get(), "the popup beneath the new modal closed");
    fixture.settle();
    assert!(fixture.by_label(BENEATH).is_none(), "the closed popup is gone from the screen");

    above.store(true, Ordering::Relaxed);
    fixture.settle().idle(6);
    assert!(above.load(Ordering::Relaxed), "a popup opened above the shown modal stays open");
    assert!(fixture.by_label(ABOVE).is_some(), "the popup above the modal shows");
}

/// A dialog whose modality the test sets, as current state.
struct Tool {
    modeless: bool,
}

impl StackDialog for Tool {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("tool")
    }

    fn modeless(&self) -> bool {
        self.modeless
    }

    fn show(&mut self, _: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        None
    }
}

/// `shows_modal` reads the open dialogs' modality as it is now: an empty host shows none; a modeless dialog alone is
/// not modal; a modal opened in this pass counts at once, with no pass run; a startup modal still queued does not;
/// closing the modal returns it to false; a dialog that turns modal while open counts.
#[trial]
fn shows_modal_follows_the_open_dialogs_modality() {
    let frames = Frames::new();
    let mut host = DialogHost::new();
    assert!(!host.shows_modal(), "an empty host shows no modal");
    host.open(Tool { modeless: true });
    assert!(!host.shows_modal(), "a modeless dialog alone is not modal");
    host.enqueue(StartupStage::Warning, Probe::<3>::new("queued"));
    assert!(!host.shows_modal(), "a startup modal still in the queue is not shown");
    host.open(Probe::<1>::new("modal"));
    assert!(host.shows_modal(), "a modal opened this pass counts before any pass runs");
    assert!(host.cancel::<Probe<1>>(&frames.ctx));
    assert!(!host.shows_modal(), "with the modal closed only the modeless dialog is open");
    host.get_mut::<Tool>().expect("the tool is open").modeless = false;
    assert!(host.shows_modal(), "the modality is the dialog's current state");
}

/// A dialog with a text field and a number field before any other control, holding `name` and `radius`.
fn first_field_dialog(name: Rc<RefCell<String>>, radius: Rc<Cell<Option<f64>>>, number_first: bool) -> Fixture {
    use craft_ui::text::{NumberField, TextField};
    Fixture::new(move |ui| {
        let mut open = true;
        Dialog::new("New Layer")
            .opened(Bind::bound(&mut open))
            .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
            .show(ui, |ui, _| {
                let mut text = name.borrow().clone();
                let mut value = radius.get();
                if number_first {
                    NumberField::new("Radius", Bind::bound(&mut value)).show(ui);
                    TextField::new("Name", Bind::bound(&mut text)).show(ui);
                } else {
                    TextField::new("Name", Bind::bound(&mut text)).show(ui);
                    NumberField::new("Radius", Bind::bound(&mut value)).show(ui);
                }
                *name.borrow_mut() = text;
                radius.set(value);
            });
    })
}

/// photocraft#15540: a dialog that opens with its first field focused selects that field's whole text, so typing
/// right away replaces the value, for a text field (New Layer's name) and a number field (Gaussian Blur's Radius).
#[trial]
fn typing_in_a_freshly_opened_dialog_replaces_its_first_field() {
    let mut typed_into = Vec::new();
    for number_first in [false, true] {
        let name = Rc::new(RefCell::new("Layer 1".to_owned()));
        let radius = Rc::new(Cell::new(Some(1.0)));
        let mut fixture = first_field_dialog(name.clone(), radius.clone(), number_first);
        fixture.settle();
        assert!(fixture.focused().is_some(), "the first field has the focus (number first: {number_first})");
        fixture.type_text("7");
        fixture.idle(2);
        typed_into.push(fixture.focused().and_then(|id| fixture.tree().value(id).map(str::to_owned)));
    }
    // Typing replaced the first field's text: the text field first, then the number field first.
    assert_eq!(typed_into, [Some("7".to_owned()), Some("7".to_owned())]);
}

/// A dialog that opens on a field that selects the name selects only the name, so typing keeps a file name's extension.
#[trial]
fn a_dialog_opening_on_a_name_field_selects_the_name_without_its_extension() {
    let name = Rc::new(RefCell::new("Area.js".to_owned()));
    let held = name.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut open = true;
        Dialog::new("Rename")
            .opened(Bind::bound(&mut open))
            .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
            .show(ui, |ui, _| {
                let mut text = held.borrow().clone();
                TextField::new("Name", Bind::bound(&mut text)).select_name_on_focus().show(ui);
                *held.borrow_mut() = text;
            });
    });
    fixture.settle();
    assert!(fixture.focused().is_some(), "the name field has the focus");
    fixture.type_text("Region");
    fixture.idle(2);
    assert_eq!(*name.borrow(), "Region.js", "typing replaced the name and kept the extension");
}

/// A dialog that opens on a single-line field whose text is longer than the field shows the text's start, as a field
/// nobody has touched does, while the whole text stays selected so typing replaces it.
#[trial]
fn a_dialog_that_opens_on_a_long_name_shows_its_start() {
    let long = "A very long source clip name from the camera card 0001 final take of the second act, scene 14".to_owned();
    let name = Rc::new(RefCell::new(long.clone()));
    let mut fixture = first_field_dialog(name.clone(), Rc::new(Cell::new(Some(1.0))), false);
    fixture.settle();
    let run = fixture.texts().iter().find(|text| text.text == long).cloned().expect("the name is painted");
    assert!(run.rect.width() > run.clip.width(), "the name is longer than its field: {run:?}");
    assert!(run.rect.left() >= run.clip.left() - 0.5, "the name's start shows, not its end: {run:?}");
    fixture.type_text("7");
    fixture.idle(2);
    assert_eq!(*name.borrow(), "7", "the whole name was selected");
}

/// A dialog around an icon picker takes its size from the picker, so the category picked does not resize or move it.
#[trial]
fn a_dialog_around_the_icon_picker_keeps_its_size_across_categories() {
    use craft_behavior::IconId;
    use craft_ui::pickers::{IconPicker, IconPickerGroup, IconPickerGroups, IconPickerItem};
    let size = std::rc::Rc::new(std::cell::Cell::new(egui::Rect::NOTHING));
    let seen = size.clone();
    let mut fixture = Fixture::new(move |ui| {
        let item = |key: u8, name: &str| IconPickerItem::new(key, name).icon(IconId::new("settings"));
        let groups = vec![
            IconPickerGroup::new("Selection", (0..40).map(|key| item(key, &format!("Tool {key}"))).collect()),
            IconPickerGroup::new("Drawing", vec![item(100, "Brush")]),
        ];
        let mut value = None;
        let mut open = true;
        let shown = Dialog::new("Icons").collection_body().opened(Bind::bound(&mut open)).show(ui, |ui, _| {
            IconPicker::new("Tool", Bind::bound(&mut value), &groups).group_display(IconPickerGroups::Filter).show(ui);
        });
        seen.set(shown.response.rect);
    });
    fixture.settle();
    let all = size.get();
    for name in ["Drawing", "All"] {
        let tab = fixture.by_label(name).expect("the category's tab");
        fixture.click(&tab).settle();
        assert_eq!(size.get(), all, "the dialog moved or resized on {name}");
    }
}

/// The width of a dialog around an icon picker of `columns` columns, with a filter tab for each of `groups`, in a
/// window of 1440 by 900.
fn icon_dialog_width(groups: &'static [&'static str], columns: usize) -> f32 {
    use craft_behavior::IconId;
    use craft_ui::pickers::{IconPicker, IconPickerGroup, IconPickerGroups, IconPickerItem};
    let size = Rc::new(Cell::new(Rect::NOTHING));
    let seen = size.clone();
    let mut fixture = Fixture::new(move |ui| {
        let groups: Vec<IconPickerGroup<u8>> = groups
            .iter()
            .enumerate()
            .map(|(at, name)| {
                let items =
                    (0..8u8).map(|key| IconPickerItem::new(at as u8 * 8 + key, format!("{name} {key}")).icon(IconId::new("settings"))).collect();
                IconPickerGroup::new(*name, items)
            })
            .collect();
        let mut value = None;
        let mut open = true;
        let shown = Dialog::new("Icons").collection_body().opened(Bind::bound(&mut open)).show(ui, |ui, _| {
            IconPicker::new("Tool", Bind::bound(&mut value), &groups)
                .group_display(IconPickerGroups::Filter)
                .large_previews()
                .columns(columns)
                .show(ui);
        });
        seen.set(shown.response.rect);
    });
    fixture.room(vec2(1440.0, 900.0)).settle();
    size.get().width()
}

/// A dialog around an icon picker is as wide as the picker's columns (storytold/wordcraft#7167): its filter row of
/// one long name among short ones asks for its tabs' own widths, not for every tab as wide as the longest, which took
/// the dialog to the most of the window it may have.
#[trial]
fn a_dialog_around_the_icon_picker_is_as_wide_as_its_columns() {
    const MANY: &[&str] = &["Communication", "Art", "Fun", "Map", "Pet", "Sky", "Sun", "Toy"];
    const ONE: &[&str] = &["Art"];
    let (many, one) = (icon_dialog_width(MANY, 12), icon_dialog_width(ONE, 12));
    assert_eq!(many, one, "the filter row widened the dialog past its 12 columns");
    assert!(icon_dialog_width(ONE, 8) < one, "8 columns make a narrower dialog than 12");
}

/// A prompt's readers give the title, message, paragraphs and buttons it shows under the same host, without a `Ui`.
#[trial]
fn a_prompts_readers_give_what_it_shows() {
    let host = Arc::new(craft_host::Host::builder(craft_host::AppInfo { id: "trial", name: "Trial", version: "0" }).build());
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| {
        shown.borrow_mut().run(ui);
    });
    fixture.host(Arc::clone(&host));
    let prompt = StandardPrompt::confirm_delete(["Layer 1"], 1).paragraph("It can't be undone.");
    let (title, message, paragraphs, buttons) =
        (prompt.shown_title(&host), prompt.shown_message(&host), prompt.shown_paragraphs(&host), prompt.shown_buttons(&host));
    dialogs.borrow_mut().open(prompt);
    fixture.idle(6);
    assert!(message.contains("Layer 1"), "the message names what it deletes: {message}");
    let painted: Vec<String> = fixture.texts().iter().map(|text| text.text.clone()).collect();
    for text in std::iter::once(&title).chain([&message]).chain(&paragraphs) {
        assert!(painted.contains(text), "{text:?} is shown: {painted:?}");
    }
    assert_eq!(buttons.iter().map(|(choice, _)| *choice).collect::<Vec<_>>(), [PromptChoice::Proceed, PromptChoice::Cancel]);
    for (_, label) in &buttons {
        assert!(fixture.by_label(label).is_some(), "the {label:?} button is shown");
    }
}

/// A question with an OK armed after half a second, shown under the same ids whatever it asks about: an install
/// approval asking about module `key`.
struct Approval {
    key: &'static str,
}

impl StackDialog for Approval {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id(self.key)
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let shown = Dialog::new("Install")
            .id_salt("approval")
            .buttons([FooterButton::new("OK", DialogRole::Accept).armed_after(0.5), FooterButton::new("Cancel", DialogRole::Cancel)])
            .show(ui, |_, _| {});
        shown.output.closed.map(|_| DialogResult::Ok(()))
    }
}

/// Tb-8 (6): a question the host puts in place of another between two frames waits its own delay before its armed OK
/// takes a click, though its footer has the same ids: the footer counted on from the question before.
#[trial]
fn a_new_question_in_place_of_another_waits_again_for_its_armed_answer() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = running(&host);
    let first = host.borrow_mut().open(Approval { key: "a" });
    fixture.frame(vec![egui::Event::WindowFocused(true)]);
    fixture.idle(60);
    let ctx = fixture.ctx().clone();
    assert!(host.borrow_mut().cancel_by_id(&ctx, first), "the first question goes");
    host.borrow_mut().open(Approval { key: "b" });
    let click_ok = |fixture: &mut Fixture| {
        let ok = fixture.by_label("OK").expect("the OK button is shown");
        fixture.click(&ok).idle(2);
    };
    click_ok(&mut fixture);
    assert!(host.borrow().is_open::<Approval>(), "a click on the new question's OK before its delay answers nothing");
    fixture.idle(60);
    click_ok(&mut fixture);
    assert!(host.borrow().is_empty(), "after its delay the OK answers it");
}

/// An idle window draws no frames, so its next pass comes after a gap of any length. The gap does not count toward an
/// armed answer's delay when the question opens after it, the window gets the focus back after it, a pointer button was
/// held through it, or the window lost the focus and got it back within it.
#[trial]
fn a_gap_without_frames_does_not_arm_an_answer() {
    const GAP: f64 = 10.0;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = running(&host);
    let waits = |fixture: &Fixture| fixture.tree().is_disabled_key(fixture.by_label("OK").expect("the OK button is shown").node);
    fixture.frame(vec![egui::Event::WindowFocused(true)]).idle(2);

    host.borrow_mut().open(Approval { key: "a" });
    fixture.advance(GAP).idle(2);
    assert!(waits(&fixture), "the question opened after the gap");
    fixture.idle(60);
    assert!(!waits(&fixture), "it arms once its delay has passed on the screen");

    fixture.frame(vec![egui::Event::WindowFocused(false)]);
    fixture.advance(GAP).frame(vec![egui::Event::WindowFocused(true)]).idle(2);
    assert!(waits(&fixture), "the window was without the focus through the gap");

    let corner = Pos2::new(1.0, 1.0);
    fixture.frame(vec![pointer::press(corner)]);
    fixture.advance(GAP).frame(vec![pointer::release(corner)]).idle(2);
    assert!(waits(&fixture), "the button was held through the gap");

    fixture.idle(60);
    assert!(!waits(&fixture), "it arms again");
    fixture.advance(GAP).frame(vec![egui::Event::WindowFocused(false), egui::Event::WindowFocused(true)]).idle(2);
    assert!(waits(&fixture), "the window lost the focus and got it back within the gap");
}

/// An armed answer waits for the focus of its window and then its delay where the window system tells no window
/// position, as on Wayland: the button stayed disabled there for as long as the question was open.
#[trial]
fn an_armed_answer_arms_in_a_window_that_reports_no_position() {
    let windows = craft_ui_test_kit::windows::Windows::new();
    let mut host = DialogHost::new();
    host.open(Approval { key: "a" });
    let mut armed_after = |focused: bool, frames: usize| {
        windows.root_info(egui::ViewportInfo { focused: Some(focused), ..Default::default() });
        let mut armed = None;
        for _ in 0..frames {
            let out = windows.frame(vec![], vec![], |ui| host.run(ui));
            let (_, tree) = out.trees.iter().rfind(|(window, _)| *window == ViewportId::ROOT).expect("the root's tree");
            let ok = tree.keys().into_iter().find(|key| tree.role_of(*key) == Some(Role::BUTTON) && tree.name_of(*key) == Some("OK"));
            armed = ok.map(|key| !tree.is_disabled_key(key));
        }
        armed
    };
    assert_eq!(armed_after(false, 60), Some(false), "the delay does not count in a window without the focus");
    assert_eq!(armed_after(true, 10), Some(false), "the focused window waits the delay");
    assert_eq!(armed_after(true, 60), Some(true), "after its delay the answer takes input");
}

/// A dialog is padded `space.pad.dialog` and its footer buttons stand `size.dialog.button_height` high (VectorCraft's
/// 22-point margin and 28-point buttons); an app that sets neither keeps a panel's padding and a push button's height.
#[trial]
fn a_dialog_takes_its_padding_and_footer_button_height_from_the_dialog_sizes() {
    let shown = |overrides: &[(&str, f32)]| {
        let mut sizes = craft_theme::AppSizes::default();
        for (path, value) in overrides {
            sizes.all.insert((*path).to_owned(), craft_theme::SizeValue::Number(*value));
        }
        let mut root = craft_ui::runtime::env::RootEnv::default();
        root.sizes = Arc::new(sizes);
        let mut fixture = Fixture::new(|ui| {
            let mut open = true;
            Dialog::new("Options").opened(Bind::bound(&mut open)).buttons([FooterButton::new("OK", DialogRole::Accept)]).show(ui, |ui, _| {
                Text::new("Body text").show(ui);
            });
        });
        fixture.root(root).room(vec2(1200.0, 800.0)).settle();
        let dialog = fixture.by_role(Role::DIALOG).first().expect("the dialog shows").rect;
        let text = fixture.texts().iter().find(|run| run.text == "Body text").expect("the body is painted").rect;
        (text.left() - dialog.left(), fixture.by_label("OK").expect("the footer's OK").rect.height())
    };
    let standard = shown(&[]);
    let dialog = shown(&[("space.pad.dialog", 30.0), ("size.dialog.button_height", 40.0)]);
    assert!(dialog.0 > standard.0 + 10.0, "a larger dialog padding moves the body in from the edge: {standard:?} then {dialog:?}");
    assert!(dialog.1 > standard.1 + 10.0, "a taller dialog button raises OK: {standard:?} then {dialog:?}");
    let follows = shown(&[("space.pad.regular", 30.0), ("size.button", 40.0)]);
    assert!(
        (follows.0 - dialog.0).abs() < 0.5 && (follows.1 - dialog.1).abs() < 0.5,
        "both follow the panel padding and the push button: {follows:?} and {dialog:?}"
    );
}

/// A dialog of the default kind, with more options than its room shows.
fn options_dialog() -> Fixture {
    Fixture::new(|ui| {
        let mut open = true;
        Dialog::new("Watermark")
            .opened(Bind::bound(&mut open))
            .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
            .show(ui, |ui, _| {
                for line in 1..=40 {
                    Text::new(format!("Option {line}")).show(ui);
                }
            });
    })
}

/// The dialog's rect and its body's room: from the top of the first option to the top of OK.
fn dialog_and_body(fixture: &Fixture) -> (Rect, f32) {
    let dialog = fixture.by_role(Role::DIALOG).into_iter().next().expect("the dialog").rect;
    let first = fixture.by_label("Option 1").expect("the first option").rect;
    let ok = fixture.by_label("OK").expect("OK").rect;
    (dialog, ok.top() - first.top())
}

/// A dialog made with `Dialog::new` resizes by its corner grip: dragged out, the dialog and the room of its scrolling
/// body grow; dragged past the window, it stops at the window's edge; dragged far in, it stops at its least size with
/// its footer still inside it.
#[trial]
fn a_default_dialog_grows_by_its_corner_and_stops_at_its_least_size() {
    let room = Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1080.0));
    let mut fixture = options_dialog();
    fixture.room(room.size());
    fixture.settle();
    let (before, body_before) = dialog_and_body(&fixture);
    assert!(before.bottom() + 80.0 < room.bottom(), "the dialog opens with room below it: {before:?}");
    let corner = before.right_bottom() - Vec2::splat(2.0);
    fixture.drag_at(corner, Vec2::new(120.0, 80.0)).settle();
    let (grown, body_grown) = dialog_and_body(&fixture);
    assert!(grown.width() > before.width() && grown.height() > before.height(), "{before:?} grew to {grown:?}");
    assert!(body_grown > body_before, "the body's room grew from {body_before} to {body_grown}");

    let corner = grown.right_bottom() - Vec2::splat(2.0);
    fixture.drag_at(corner, Vec2::new(4000.0, 4000.0)).settle();
    let (widest, _) = dialog_and_body(&fixture);
    assert!(room.contains_rect(widest), "dragged past the window, the dialog {widest:?} stays inside it");

    let corner = widest.right_bottom() - Vec2::splat(2.0);
    fixture.drag_at(corner, Vec2::new(-4000.0, -4000.0)).settle();
    let (least, _) = dialog_and_body(&fixture);
    assert!(least.width() > 0.0 && least.height() > 0.0, "the dialog keeps a size: {least:?}");
    assert!(least.width() < before.width() && least.height() < before.height(), "it shrank from {before:?} to {least:?}");
    assert!(least.width() >= 240.0 - 0.5 && least.height() >= 120.0 - 0.5, "it stops at the default least size of 240x120: {least:?}");
    let ok = fixture.by_label("OK").expect("OK at the least size").rect;
    assert!(least.contains_rect(ok), "OK {ok:?} stays inside the dialog {least:?}");
}

/// A dialog its content opens below the default least size of 240x120 does not jump to it when a grip is dragged: the edge
/// follows the pointer outward, stays where it opened inward, and the other axis keeps its size
/// (storytold/craft-libs#12087).
#[trial]
fn a_small_dialog_does_not_jump_to_its_least_size_when_a_grip_is_dragged() {
    let open = || {
        let mut fixture = Fixture::new(|ui| {
            let mut open = true;
            Dialog::new("Note").opened(Bind::bound(&mut open)).buttons([FooterButton::new("OK", DialogRole::Accept)]).show(ui, |ui, _| {
                Text::new("Option 1").show(ui);
            });
        });
        fixture.room(Vec2::new(1920.0, 1080.0));
        fixture.settle();
        let rect = dialog_and_body(&fixture).0;
        (fixture, rect)
    };
    let (_, opened) = open();
    assert!(opened.height() < 120.0 - 4.0, "the content opens the dialog below the least height: {opened:?}");
    let bottom = Pos2::new(opened.center().x, opened.bottom() - 2.0);
    let right = Pos2::new(opened.right() - 2.0, opened.center().y);
    for (from, by, grown) in [
        (bottom, Vec2::new(0.0, -20.0), Vec2::ZERO),
        (bottom, Vec2::new(0.0, 5.0), Vec2::new(0.0, 5.0)),
        (bottom, Vec2::new(0.0, 60.0), Vec2::new(0.0, 60.0)),
        (right, Vec2::new(40.0, 0.0), Vec2::new(40.0, 0.0)),
    ] {
        let (mut fixture, before) = open();
        fixture.drag_at(from, by).settle();
        let after = dialog_and_body(&fixture).0;
        assert!((after.size() - before.size() - grown).abs().max_elem() < 1.0, "a drag by {by:?}: {before:?} became {after:?}");
    }
}

/// A small dialog the user resized below its least size keeps that size through the next resize, and takes a least size
/// raised afterwards.
#[trial]
fn a_small_dialog_the_user_resized_grows_only_when_its_least_size_is_raised() {
    let least = std::rc::Rc::new(std::cell::Cell::new(Vec2::new(240.0, 120.0)));
    let given = least.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut open = true;
        let least = given.get();
        Dialog::new("Note")
            .overlay(|overlay| overlay.min_size(least))
            .opened(Bind::bound(&mut open))
            .buttons([FooterButton::new("OK", DialogRole::Accept)])
            .show(ui, |ui, _| {
                Text::new("Option 1").show(ui);
            });
    });
    fixture.room(Vec2::new(1920.0, 1080.0));
    fixture.settle();
    let opened = dialog_and_body(&fixture).0;
    for by in [40.0, 30.0] {
        let before = dialog_and_body(&fixture).0;
        fixture.drag_at(Pos2::new(before.right() - 2.0, before.center().y), Vec2::new(by, 0.0)).settle();
        let after = dialog_and_body(&fixture).0;
        assert!((after.size() - before.size() - Vec2::new(by, 0.0)).abs().max_elem() < 1.0, "a drag by {by}: {before:?} became {after:?}");
    }
    assert!(opened.height() < 120.0 - 4.0, "the dialog stands below its least height: {opened:?}");
    least.set(Vec2::new(240.0, 200.0));
    fixture.settle();
    let raised = dialog_and_body(&fixture).0;
    assert!((raised.height() - 200.0).abs() < 1.0, "the raised least height applies: {raised:?}");
}

/// Each axis of a small dialog the user resized has its own least size: one raised for the width, or lowered for the
/// height, leaves the height the user has.
#[trial]
fn a_small_dialog_the_user_resized_keeps_its_height_when_only_the_least_width_is_raised() {
    let least = std::rc::Rc::new(std::cell::Cell::new(Vec2::new(240.0, 120.0)));
    let given = least.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut open = true;
        let least = given.get();
        Dialog::new("Note")
            .overlay(|overlay| overlay.min_size(least))
            .opened(Bind::bound(&mut open))
            .buttons([FooterButton::new("OK", DialogRole::Accept)])
            .show(ui, |ui, _| {
                Text::new("Option 1").show(ui);
            });
    });
    fixture.room(Vec2::new(1920.0, 1080.0));
    fixture.settle();
    let opened = dialog_and_body(&fixture).0;
    fixture.drag_at(Pos2::new(opened.right() - 2.0, opened.center().y), Vec2::new(40.0, 0.0)).settle();
    let sized = dialog_and_body(&fixture).0;
    assert!(sized.height() < 120.0 - 4.0, "the dialog stands below its least height: {sized:?}");
    let wider = sized.width() + 50.0;
    for (given, size) in [
        (Vec2::new(240.0, 118.0), sized.size()),
        (Vec2::new(wider, 120.0), Vec2::new(wider, sized.height())),
        (Vec2::new(wider, 200.0), Vec2::new(wider, 200.0)),
    ] {
        least.set(given);
        fixture.settle();
        let shown = dialog_and_body(&fixture).0;
        assert!((shown.size() - size).abs().max_elem() < 1.0, "a least size of {given:?}: {sized:?} became {shown:?}");
    }
}

/// The keyboard's Size mode takes a small dialog back to the size it had when the mode started, and no smaller.
#[trial]
fn a_small_dialog_grown_by_the_keyboard_shrinks_back_to_where_it_started() {
    let mut fixture = Fixture::new(|ui| {
        let mut open = true;
        Dialog::new("Note").opened(Bind::bound(&mut open)).buttons([FooterButton::new("OK", DialogRole::Accept)]).show(ui, |ui, _| {
            Text::new("Option 1").show(ui);
        });
    });
    fixture.room(Vec2::new(1920.0, 1080.0));
    fixture.settle();
    let opened = dialog_and_body(&fixture).0;
    assert!(opened.height() < 120.0 - 4.0, "the content opens the dialog below the least height: {opened:?}");
    assert!(commands::fire(fixture.ctx(), WindowCommand::Size, FireSource::Menu), "the dialog resizes by the keyboard");
    fixture.settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    let grown = dialog_and_body(&fixture).0;
    assert!(grown.height() > opened.height() + 2.0, "Down grows it: {opened:?} became {grown:?}");
    for _ in 0..2 {
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        let back = dialog_and_body(&fixture).0;
        assert!((back.size() - opened.size()).abs().max_elem() < 1.0, "Up takes it back: {opened:?} became {back:?}");
    }
}

/// A least height raised while the user still widens a small dialog, by a drag or in the keyboard's Size mode, applies
/// to it as one raised afterwards does, also when its saved size is fitted to the room only then.
#[trial]
fn a_small_dialog_grows_when_its_least_height_is_raised_during_a_resize() {
    for (keyboard, fitted) in [(false, true), (true, true), (false, false), (true, false)] {
        let given = std::rc::Rc::new(std::cell::Cell::new((120.0, fitted)));
        let shown = given.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut open = true;
            let (least, fits) = shown.get();
            Dialog::new("Note")
                .overlay(|overlay| overlay.min_size(Vec2::new(240.0, least)).fit(OverlayFit::Resizable).fit_saved_layer_size_to_room(fits))
                .opened(Bind::bound(&mut open))
                .buttons([FooterButton::new("OK", DialogRole::Accept)])
                .show(ui, |ui, _| {
                    Text::new("Option 1").show(ui);
                });
        });
        fixture.room(Vec2::new(1920.0, 1080.0));
        fixture.settle();
        let opened = dialog_and_body(&fixture).0;
        assert!(opened.height() < 120.0 - 4.0, "the content opens the dialog below the least height: {opened:?}");
        let edge = Pos2::new(opened.right() - 2.0, opened.center().y);
        let widen = |fixture: &mut Fixture, by: f32| {
            if keyboard {
                fixture.key(Key::ArrowRight, Modifiers::NONE);
            } else {
                fixture.frame(vec![pointer::moved(edge + Vec2::new(by, 0.0))]);
            }
            fixture.idle(2);
        };
        if keyboard {
            assert!(commands::fire(fixture.ctx(), WindowCommand::Size, FireSource::Menu), "the dialog resizes by the keyboard");
            fixture.settle();
        } else {
            fixture.frame(vec![pointer::moved(edge)]).frame(vec![pointer::press(edge)]);
        }
        widen(&mut fixture, 20.0);
        let started = dialog_and_body(&fixture).0;
        assert!(started.width() > opened.width() + 2.0, "keyboard={keyboard} fitted={fitted}: the resize runs: {opened:?} became {started:?}");
        assert!(
            (started.height() - opened.height()).abs() < 1.0,
            "keyboard={keyboard} fitted={fitted}: its height stays: {opened:?} became {started:?}"
        );
        given.set((130.0, fitted));
        widen(&mut fixture, 40.0);
        if keyboard {
            fixture.key(Key::Enter, Modifiers::NONE).settle();
        } else {
            fixture.frame(vec![pointer::release(edge + Vec2::new(40.0, 0.0))]).settle();
        }
        // A saved size takes a raised least size only while it is fitted to the room.
        given.set((130.0, true));
        fixture.settle();
        let ended = dialog_and_body(&fixture).0;
        assert!(ended.width() > started.width() + 2.0, "keyboard={keyboard} fitted={fitted}: the resize went on: {started:?} became {ended:?}");
        assert!((ended.height() - 130.0).abs() < 1.0, "keyboard={keyboard} fitted={fitted}: the raised least height applies: {ended:?}");
    }
}

/// A move by the keyboard and a resize of the width leave a small dialog's height as the user left it: one resized, then
/// moved or widened while its least height is lowered a little, keeps its height once that least height is back. It does
/// so too when its saved size is fitted to the room only afterwards.
#[trial]
fn a_small_dialog_moved_or_widened_keeps_its_height_when_its_least_height_comes_back() {
    for (fitted, moved) in [(true, false), (false, true), (true, true), (false, false)] {
        let given = std::rc::Rc::new(std::cell::Cell::new((120.0, fitted)));
        let shown = given.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut open = true;
            let (least, fits) = shown.get();
            Dialog::new("Note")
                .overlay(|overlay| overlay.min_size(Vec2::new(240.0, least)).fit(OverlayFit::Resizable).fit_saved_layer_size_to_room(fits))
                .opened(Bind::bound(&mut open))
                .buttons([FooterButton::new("OK", DialogRole::Accept)])
                .show(ui, |ui, _| {
                    Text::new("Option 1").show(ui);
                });
        });
        fixture.room(Vec2::new(1920.0, 1080.0));
        fixture.settle();
        let opened = dialog_and_body(&fixture).0;
        fixture.drag_at(Pos2::new(opened.right() - 2.0, opened.center().y), Vec2::new(40.0, 0.0)).settle();
        given.set((119.0, fitted));
        fixture.settle();
        let before = dialog_and_body(&fixture).0;
        assert!(before.height() < 119.0 - 4.0, "fitted={fitted}: the dialog stands below its least height: {before:?}");
        if moved {
            assert!(commands::fire(fixture.ctx(), WindowCommand::Move, FireSource::Menu), "the dialog moves by the keyboard");
            fixture.settle();
            fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
            fixture.key(Key::Enter, Modifiers::NONE).settle();
        } else {
            fixture.drag_at(Pos2::new(before.right() - 2.0, before.center().y), Vec2::new(40.0, 0.0)).settle();
        }
        given.set((120.0, true));
        fixture.settle();
        let after = dialog_and_body(&fixture).0;
        assert!(after.right() > before.right() + 0.5, "fitted={fitted} moved={moved}: its right edge follows: {before:?} became {after:?}");
        assert!((after.height() - before.height()).abs() < 1.0, "fitted={fitted} moved={moved}: it keeps its height: {before:?} became {after:?}");
    }
}

/// A dialog below its least height keeps its height record when a window too low for it shortens it and the user drags
/// its width there, whatever the least height is meanwhile: back in the large window with its first least height, it does
/// not grow to that height.
#[trial]
fn a_small_dialog_widened_in_a_low_window_does_not_grow_to_its_least_height_afterwards() {
    for least in [100.0, 119.0, 120.0, 130.0] {
        let given = std::rc::Rc::new(std::cell::Cell::new(120.0));
        let shown = given.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut open = true;
            Dialog::new("Note")
                .overlay(|overlay| overlay.min_size(Vec2::new(240.0, shown.get())).fit(OverlayFit::Resizable).fit_saved_layer_size_to_room(true))
                .opened(Bind::bound(&mut open))
                .buttons([FooterButton::new("OK", DialogRole::Accept)])
                .show(ui, |ui, _| {
                    Text::new("Option 1").show(ui);
                });
        });
        let large = Vec2::new(1920.0, 1080.0);
        fixture.window(large).settle();
        let opened = dialog_and_body(&fixture).0;
        fixture.drag_at(Pos2::new(opened.right() - 2.0, opened.center().y), Vec2::new(40.0, 0.0)).settle();
        given.set(least);
        fixture.window(Vec2::new(1920.0, 100.0)).settle();
        let low = dialog_and_body(&fixture).0;
        assert!(low.height() < opened.height() - 4.0, "{least}: the window shortens the dialog: {opened:?} became {low:?}");
        fixture.drag_at(Pos2::new(low.right() - 2.0, low.center().y), Vec2::new(40.0, 0.0)).settle();
        let wide = dialog_and_body(&fixture).0;
        assert!(wide.width() > low.width() + 20.0, "{least}: the drag widens it: {low:?} became {wide:?}");
        given.set(120.0);
        fixture.window(large).settle();
        let after = dialog_and_body(&fixture).0;
        assert!((after.height() - wide.height()).abs() < 1.0, "{least}: it keeps its height: {wide:?} became {after:?}");
    }
}

/// A `Dialog::new` the user resized keeps its `DragBounds::TitleVisible` rule: dragged by its title past the window's
/// corner it hangs past the edges, and still hangs once the drag ends, with its title strip inside the window.
#[trial]
fn a_resized_dialog_keeps_its_title_visible_hang_after_a_drag_ends() {
    use craft_ui::contract::overlay::DragBounds;
    let room = Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1080.0));
    let mut fixture = Fixture::new(|ui| {
        let mut open = true;
        Dialog::new("Watermark")
            .drag_bounds(DragBounds::TitleVisible)
            .opened(Bind::bound(&mut open))
            .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
            .show(ui, |ui, _| {
                for line in 1..=40 {
                    Text::new(format!("Option {line}")).show(ui);
                }
            });
    });
    fixture.room(room.size());
    fixture.settle();
    let (before, _) = dialog_and_body(&fixture);
    fixture.drag_at(before.right_bottom() - Vec2::splat(2.0), Vec2::new(120.0, 80.0)).settle();
    let (resized, _) = dialog_and_body(&fixture);
    assert!(resized.width() > before.width() && resized.height() > before.height(), "the corner drag resized it: {before:?} to {resized:?}");

    let title =
        fixture.by_role(Role::HEADING).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Watermark")).expect("the title");
    fixture.drag(&title, Vec2::new(4000.0, 4000.0)).settle();
    let (moved, _) = dialog_and_body(&fixture);
    assert!(moved.right() > room.right() + 1.0 && moved.bottom() > room.bottom() + 1.0, "the dialog hangs past the corner: {moved:?} in {room:?}");
    assert!(moved.left() < room.right() && moved.top() < room.bottom(), "its title strip stays inside the window: {moved:?} in {room:?}");
    fixture.settle();
    let (rested, _) = dialog_and_body(&fixture);
    assert_eq!(rested, moved, "the dialog stays where the drag left it, hanging past the window");
}

/// A dialog whose least size is larger than the room it is shown in still stops at the room's edges when a grip is
/// dragged: the room wins over the least size, on both axes and from either side.
#[trial]
fn a_dialog_resize_stops_at_the_room_even_below_its_least_size() {
    let room = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
    let mut fixture = Fixture::new(|ui| {
        let mut open = true;
        Dialog::new("Watermark")
            .overlay(|overlay| overlay.min_size(Vec2::new(1000.0, 700.0)))
            .opened(Bind::bound(&mut open))
            .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
            .show(ui, |ui, _| {
                for line in 1..=40 {
                    Text::new(format!("Option {line}")).show(ui);
                }
            });
    });
    fixture.room(room.size());
    fixture.settle();
    let (before, _) = dialog_and_body(&fixture);
    assert!(room.contains_rect(before), "the dialog opens inside the room: {before:?}");
    let right = Pos2::new(before.right() - 2.0, before.center().y);
    fixture.drag_at(right, Vec2::new(40.0, 0.0)).settle();
    let (wider, _) = dialog_and_body(&fixture);
    assert!(wider.right() <= room.right() + 0.5, "dragged right, the dialog {wider:?} stays inside the room");
    let bottom = Pos2::new(wider.center().x, wider.bottom() - 2.0);
    fixture.drag_at(bottom, Vec2::new(0.0, 40.0)).settle();
    let (taller, _) = dialog_and_body(&fixture);
    assert!(taller.bottom() <= room.bottom() + 0.5, "dragged down, the dialog {taller:?} stays inside the room");
    let left = Pos2::new(taller.left() + 2.0, taller.center().y);
    fixture.drag_at(left, Vec2::new(-40.0, 0.0)).settle();
    let (left_wider, _) = dialog_and_body(&fixture);
    assert!(left_wider.left() >= room.left() - 0.5, "dragged left, the dialog {left_wider:?} stays inside the room");
}

/// A remembered `Dialog::new` the user enlarged in a big window opens inside a smaller one, with its footer on screen,
/// and shows at the larger size again when the window grows back.
#[trial]
fn a_remembered_default_dialog_opens_inside_a_smaller_window() {
    let open = Rc::new(Cell::new(true));
    let mut fixture = Fixture::new({
        let open = open.clone();
        move |ui| {
            let mut now = open.get();
            Dialog::new("Watermark")
                .remember(craft_ui::contract::SaveKey::new("craft_ui_panels_tests.remembered_default_dialog"))
                .opened(Bind::bound(&mut now))
                .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
                .show(ui, |ui, _| {
                    for line in 1..=40 {
                        Text::new(format!("Option {line}")).show(ui);
                    }
                });
            open.set(now);
        }
    });
    fixture.room(vec2(1920.0, 1080.0));
    fixture.settle();
    let (before, _) = dialog_and_body(&fixture);
    fixture.drag_at(before.right_bottom() - Vec2::splat(2.0), Vec2::new(4000.0, 4000.0)).settle();
    let (large, _) = dialog_and_body(&fixture);
    assert!(large.height() > before.height() + 100.0, "the dialog grew: {before:?} to {large:?}");
    open.set(false);
    fixture.settle();
    let small = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
    fixture.room(small.size());
    open.set(true);
    fixture.settle();
    let (reopened, _) = dialog_and_body(&fixture);
    assert!(small.contains_rect(reopened), "reopened in a smaller window, the dialog {reopened:?} stays inside it");
    let ok = fixture.by_label("OK").expect("OK").rect;
    assert!(small.contains_rect(ok), "OK {ok:?} is on screen");
    open.set(false);
    fixture.settle();
    fixture.room(large.size() + vec2(200.0, 200.0));
    open.set(true);
    fixture.settle();
    let (again, _) = dialog_and_body(&fixture);
    assert!((again.size() - large.size()).abs().max_elem() < 1.0, "the larger window shows the dialog at {large:?} again, not {again:?}");
}

/// A dialog that lost its grips opens at its content's size where the user left it, not at a size saved while it had
/// them, which no grip could change back.
#[trial]
fn a_dialog_without_grips_leaves_a_saved_size() {
    let (open, grips) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(true)));
    let mut fixture = Fixture::new({
        let (open, grips) = (open.clone(), grips.clone());
        move |ui| {
            let mut now = open.get();
            let dialog = Dialog::new("Picker").remember(craft_ui::contract::SaveKey::new("craft_ui_panels_tests.dialog_without_grips"));
            let dialog = if grips.get() { dialog } else { dialog.resizable(false) };
            dialog.opened(Bind::bound(&mut now)).buttons([FooterButton::new("OK", DialogRole::Accept)]).show(ui, |ui, _| {
                Text::new("Option 1").show(ui);
            });
            open.set(now);
        }
    });
    fixture.room(vec2(1280.0, 800.0));
    fixture.settle();
    let (before, _) = dialog_and_body(&fixture);
    fixture.drag_at(before.right_bottom() - Vec2::splat(2.0), Vec2::new(200.0, 150.0)).settle();
    let (large, _) = dialog_and_body(&fixture);
    assert!(large.width() > before.width() + 100.0 && large.height() > before.height() + 100.0, "the dialog grew: {before:?} to {large:?}");
    open.set(false);
    fixture.settle();
    grips.set(false);
    open.set(true);
    fixture.settle();
    let (reopened, _) = dialog_and_body(&fixture);
    assert!(reopened.width() < large.width() - 100.0 && reopened.height() < large.height() - 100.0, "{reopened:?} kept the size of {large:?}");
    assert!((reopened.min - large.min).abs().max_elem() < 1.0, "the dialog {reopened:?} stays where {large:?} was");
}

/// A field with the options bar's keys (`NumberKeys::Bar`) in a dialog that Escape closes: the Escape is the dialog's,
/// and the field's typing ends as a plain field's does (back to the value from before the typing), not with the value
/// the field took the focus with; the dialog's Cancel discards the rest.
#[trial]
fn escape_in_a_closing_dialog_ends_a_bar_fields_typing_as_a_plain_fields() {
    use craft_ui::text::{NumberField, NumberKeys};
    let radius = Rc::new(Cell::new(Some(1.0)));
    let held = Rc::clone(&radius);
    let mut fixture = Fixture::new(move |ui| {
        let mut open = true;
        Dialog::new("Blur")
            .opened(Bind::bound(&mut open))
            .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
            .show(ui, |ui, _| {
                let mut value = held.get();
                NumberField::new("Radius", Bind::bound(&mut value)).keys(NumberKeys::Bar).show(ui);
                held.set(value);
            });
    });
    fixture.settle();
    assert!(fixture.focused().is_some(), "the field has the focus");
    fixture.key(egui::Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(radius.get(), Some(2.0), "a step applies at once");
    fixture.key(egui::Key::A, Modifiers::COMMAND).type_text("7").settle();
    fixture.key(egui::Key::Escape, Modifiers::NONE).settle();
    assert_eq!(radius.get(), Some(2.0), "Escape drops the typing back to the value before it");
}

/// Escape while the button that pressed a number field is still down cancels that press and the wheel edit under it, and
/// the dialog stays open, whatever the app lets a drag in the body do.
#[trial]
fn escape_under_a_fields_held_press_cancels_its_wheel_edit_and_keeps_the_dialog() {
    use craft_ui::runtime::env::ScrubDrags;
    use craft_ui::text::NumberField;
    for policy in [ScrubDrags::FieldAndLabel, ScrubDrags::LabelOnly, ScrubDrags::Off] {
        let radius = Rc::new(Cell::new(Some(1.0)));
        let open = Rc::new(Cell::new(true));
        let (held, shown) = (Rc::clone(&radius), Rc::clone(&open));
        let mut fixture = Fixture::new(move |ui| {
            let mut is_open = shown.get();
            Dialog::new("Blur")
                .opened(Bind::bound(&mut is_open))
                .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
                .show(ui, |ui, _| {
                    TextField::new("Name", Bind::bound(&mut String::from("Layer 1"))).show(ui);
                    let mut value = held.get();
                    NumberField::new("Radius", Bind::bound(&mut value)).show(ui);
                    held.set(value);
                });
            shown.set(is_open);
        });
        fixture.root_value(policy).settle();
        let at = fixture.by_label("Radius").expect("the number field").center();
        fixture.frame(vec![pointer::moved(at), pointer::press(at)]).frame(vec![pointer::wheel_lines(1.0)]);
        assert_eq!(radius.get(), Some(2.0), "{policy:?}: the wheel steps the pressed field");
        fixture.key(egui::Key::Escape, Modifiers::NONE);
        fixture.frame(vec![pointer::release(at)]).settle();
        assert_eq!(radius.get(), Some(1.0), "{policy:?}: Escape puts the value back");
        assert!(open.get(), "{policy:?}: the dialog stays open");
    }
}

/// A field with the options bar's keys (`NumberKeys::Bar`) in a dialog that Escape closes keeps the focus after Enter, as
/// a plain field does: the dialog keeps today's keys. Enter here is the field's alone (`NumberEnter::Commits`), so the
/// dialog stays open and the next arrow key steps the same field.
#[trial]
fn enter_in_a_closing_dialog_keeps_a_bar_fields_focus() {
    use craft_ui::text::{NumberEnter, NumberField, NumberKeys};
    let radius = Rc::new(Cell::new(Some(1.0)));
    let open = Rc::new(Cell::new(true));
    let (held, shown) = (Rc::clone(&radius), Rc::clone(&open));
    let mut fixture = Fixture::new(move |ui| {
        let mut is_open = shown.get();
        Dialog::new("Blur")
            .opened(Bind::bound(&mut is_open))
            .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
            .show(ui, |ui, _| {
                let mut value = held.get();
                NumberField::new("Radius", Bind::bound(&mut value)).keys(NumberKeys::Bar).show(ui);
                held.set(value);
            });
        shown.set(is_open);
    });
    let mut root = craft_ui::runtime::env::RootEnv::new();
    root.values.set(NumberEnter::Commits);
    fixture.root(root).settle();
    assert!(fixture.focused().is_some(), "the field has the focus");
    fixture.key(egui::Key::A, Modifiers::COMMAND).type_text("7").key(egui::Key::Enter, Modifiers::NONE).settle();
    assert_eq!(radius.get(), Some(7.0), "Enter commits the typed value");
    assert!(open.get(), "the field's Enter leaves the dialog open");
    assert!(fixture.focused().is_some(), "the field keeps the focus after Enter");
    fixture.key(egui::Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(radius.get(), Some(8.0), "the next arrow key steps the field");
}

/// A resizable dialog whose body is a pick list (`LeastWidth::ListDialog`) opens at least `size.dialog.list` wide over a
/// narrow body, so it keeps one width as a search narrows its rows, where a dialog without the role follows its content;
/// an app that sets no list width keeps its list dialogs as wide as its others. Guards against a list dialog's least
/// width lost in a resizable modal layer, which the size it opens at bypassed.
#[trial]
fn a_list_dialog_opens_at_the_apps_list_width_over_a_narrow_body() {
    let shown = |list: Option<f32>, role: Option<craft_ui::contract::LeastWidth>| {
        let mut sizes = craft_theme::AppSizes::default();
        if let Some(list) = list {
            sizes.all.insert("size.dialog.list".to_owned(), craft_theme::SizeValue::Number(list));
        }
        let mut root = craft_ui::runtime::env::RootEnv::default();
        root.sizes = Arc::new(sizes);
        let mut fixture = Fixture::new(move |ui| {
            let mut open = true;
            let mut dialog =
                Dialog::new("Presets").opened(Bind::bound(&mut open)).resizable(true).buttons([FooterButton::new("OK", DialogRole::Accept)]);
            if let Some(role) = role {
                dialog = dialog.least_width(role);
            }
            dialog.show(ui, |ui, _| {
                Text::new("Short").show(ui);
            });
        });
        fixture.root(root).room(vec2(1400.0, 900.0)).settle();
        dialog_rect(&fixture).expect("the dialog shows").width()
    };
    let list = Some(craft_ui::contract::LeastWidth::ListDialog);
    let plain = shown(Some(700.0), None);
    let wide = shown(Some(700.0), list);
    assert!(wide >= 700.0, "the list dialog opens at least the app's list width: {wide}");
    assert!(wide > plain + 100.0, "a dialog without the role keeps to its content: {plain} against {wide}");
    let unset = shown(None, list);
    assert!((unset - shown(None, None)).abs() < 0.5, "with no list width set, a list dialog is as wide as any other: {unset}");
}

/// A content-sized dialog whose body is a table (`LeastWidth::TableDialog`) opens at least `size.dialog.table` wide over
/// a narrower body, where a dialog without the role follows its content; an app that sets no table width keeps its
/// table dialogs as wide as its others (the token follows `size.dialog.least`).
#[trial]
fn a_table_dialog_opens_at_the_apps_table_width_and_follows_the_least_width_unset() {
    let shown = |table: Option<f32>, role: Option<craft_ui::contract::LeastWidth>| {
        let mut sizes = craft_theme::AppSizes::default();
        if let Some(table) = table {
            sizes.all.insert("size.dialog.table".to_owned(), craft_theme::SizeValue::Number(table));
        }
        let mut root = craft_ui::runtime::env::RootEnv::default();
        root.sizes = Arc::new(sizes);
        let mut fixture = Fixture::new(move |ui| {
            let mut open = true;
            let mut dialog = Dialog::new("Relink").opened(Bind::bound(&mut open)).buttons([FooterButton::new("OK", DialogRole::Accept)]);
            if let Some(role) = role {
                dialog = dialog.least_width(role);
            }
            dialog.show(ui, |ui, _| {
                Text::new("Short").show(ui);
            });
        });
        fixture.root(root).room(vec2(1400.0, 900.0)).settle();
        dialog_rect(&fixture).expect("the dialog shows").width()
    };
    let table = Some(craft_ui::contract::LeastWidth::TableDialog);
    let plain = shown(Some(700.0), None);
    let wide = shown(Some(700.0), table);
    assert!(wide >= 700.0, "the table dialog opens at least the app's table width: {wide}");
    assert!(wide > plain + 100.0, "a dialog without the role keeps to its content: {plain} against {wide}");
    let unset = shown(None, table);
    assert!((unset - shown(None, None)).abs() < 0.5, "with no table width set, a table dialog is as wide as any other: {unset}");
}

/// A dialog dragged by its title stays where it was dropped when it closes and opens again and when the window
/// shrinks: it does not snap back to the middle of the window.
#[trial]
fn a_dragged_dialog_keeps_its_place_when_reopened_and_resized() {
    let open = Rc::new(Cell::new(true));
    let mut fixture = Fixture::new({
        let open = open.clone();
        move |ui| {
            let mut now = open.get();
            Dialog::new("Export").opened(Bind::bound(&mut now)).buttons([FooterButton::new("OK", DialogRole::Accept)]).show(ui, |ui, _| {
                Text::new("Export body").show(ui);
            });
            open.set(now);
        }
    });
    fixture.room(vec2(1600.0, 960.0)).settle();
    let dialog = |fixture: &Fixture| fixture.by_role(Role::DIALOG).first().expect("the dialog shows").rect;
    let before = dialog(&fixture);
    let title = fixture.texts().iter().find(|run| run.text == "Export").expect("the title is painted").rect;
    let by = vec2(80.0, 60.0);
    fixture.drag_at(title.center(), by).settle();
    let moved = dialog(&fixture);
    let shift = moved.min - before.min;
    assert!(shift.x > by.x / 2.0 && shift.y > by.y / 2.0, "the dialog follows the drag: {before:?} then {moved:?}");
    open.set(false);
    fixture.settle();
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "the dialog closes");
    open.set(true);
    fixture.settle();
    let reopened = dialog(&fixture);
    assert!(reopened.min.distance(moved.min) < 1.0, "reopening keeps the dragged place: {moved:?} then {reopened:?}");
    fixture.room(vec2(1500.0, 900.0)).settle();
    let resized = dialog(&fixture);
    assert!(resized.min.distance(moved.min) < 1.0, "a smaller window keeps the dragged place: {moved:?} then {resized:?}");
}

/// The unsaved question answered once asks again when the app opens it again (the next package's question): its
/// open state is the app's, not a slot that outlives the answer.
#[trial]
fn an_answered_unsaved_question_shows_again_when_opened_again() {
    let open = Rc::new(Cell::new(true));
    let answers = Rc::new(Cell::new(0));
    let mut fixture = Fixture::new({
        let (open, answers) = (open.clone(), answers.clone());
        move |ui| {
            let mut now = open.get();
            if UnsavedChangesDialog::new(CloseScope::Close, "package.pkg").opened(Bind::bound(&mut now)).show(ui).answer.is_some() {
                answers.set(answers.get() + 1);
            }
            open.set(now);
        }
    });
    for round in 0..2 {
        open.set(true);
        fixture.idle(6);
        let cancel = fixture.by_label("Cancel").unwrap_or_else(|| panic!("open {round}: the question shows"));
        fixture.click(&cancel).idle(4);
        assert_eq!(answers.get(), round + 1, "open {round}: Cancel answers");
        assert!(!open.get() && fixture.by_label("Cancel").is_none(), "open {round}: the answer closes the question");
    }
}

/// The unsaved question shown without an `opened` binding asks afresh after an answer: the next question, under the
/// same id, opens without the app giving it an id of its own.
#[trial]
fn an_unbound_unsaved_question_opens_again_after_an_answer() {
    let asking = Rc::new(Cell::new(true));
    let answers = Rc::new(Cell::new(0));
    let mut fixture = Fixture::new({
        let (asking, answers) = (asking.clone(), answers.clone());
        move |ui| {
            if asking.get() && UnsavedChangesDialog::new(CloseScope::Close, "package.pkg").show(ui).answer.is_some() {
                answers.set(answers.get() + 1);
                asking.set(false);
            }
        }
    });
    for round in 0..2 {
        asking.set(true);
        fixture.idle(6);
        let cancel = fixture.by_label("Cancel").unwrap_or_else(|| panic!("question {round}: it shows"));
        fixture.click(&cancel).idle(4);
        assert_eq!(answers.get(), round + 1, "question {round}: Cancel answers");
        assert!(fixture.by_label("Cancel").is_none(), "question {round}: the answer closes the question");
    }
}

/// An alert moves by its title row, as every dialog does: a prompt was fixed in place, so a message over the part of
/// the window the user had to see could not be moved aside.
#[trial]
fn an_alert_moves_by_its_title_row() {
    let dialog = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&dialog);
    let mut fixture = Fixture::new(move |ui| {
        let mut open = true;
        seen.set(Alert::new("Could not open", "The file is damaged.").opened(Bind::bound(&mut open)).show(ui).response.rect);
    });
    fixture.idle(6);
    let before = dialog.get();
    // In the title row, past the title text and short of the row's end.
    let at = Pos2::new(before.center().x + 40.0, before.top() + 20.0);
    assert!(before.is_positive(), "the alert shows");
    fixture.drag_at(at, vec2(40.0, 30.0)).idle(4);
    assert_eq!(dialog.get().min - before.min, vec2(40.0, 30.0), "the alert moved with the drag");
}

/// A modal dialog with a name field that finishes in the pass after `finish` is set, as a held OK the app accepted does.
struct Renaming {
    name: String,
    finish: Arc<AtomicBool>,
}

impl StackDialog for Renaming {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("renaming")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        Dialog::new("Rename").id_salt("renaming").show(ui, |ui, _| {
            TextField::new("New name", Bind::bound(&mut self.name)).show(ui);
        });
        self.finish.load(Ordering::Relaxed).then_some(DialogResult::Ok(()))
    }
}

/// A dialog the host removes in the pass its body ran gives up the keyboard in that pass: the next frame's typing goes
/// to the field the dialog opened from, and that frame sees no modal layer.
#[trial]
fn a_dialog_that_finishes_after_its_pass_ran_hands_the_next_keys_to_its_opener() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let below = Rc::new(RefCell::new(String::new()));
    let modal_seen = Rc::new(RefCell::new(Vec::new()));
    let (shown, field, seen) = (Rc::clone(&host), Rc::clone(&below), Rc::clone(&modal_seen));
    let mut fixture = Fixture::new(move |ui| {
        seen.borrow_mut().push(any_open(ui.ctx(), OpenFilter::Modal));
        TextField::new("Layer name", Bind::bound(&mut *field.borrow_mut())).show(ui);
        shown.borrow_mut().run(ui);
    });
    fixture.settle();
    let opener = fixture.by_label("Layer name").expect("the window's field shows");
    fixture.click(&opener).settle();
    let finish = Arc::new(AtomicBool::new(false));
    host.borrow_mut().open(Renaming { name: String::new(), finish: Arc::clone(&finish) });
    fixture.settle();
    let in_dialog = fixture.by_label("New name").expect("the dialog's field shows");
    assert_eq!(fixture.tree().focused_key(), in_dialog.node, "the dialog's field has the keyboard");
    finish.store(true, Ordering::Relaxed);
    fixture.frame(Vec::new());
    assert!(!host.borrow().is_open::<Renaming>(), "the dialog finished");
    assert_eq!(fixture.passes(), 1, "the frame the dialog finished in ran one pass");
    modal_seen.borrow_mut().clear();
    fixture.frame(vec![egui::Event::Text("x".to_owned())]);
    assert_eq!(modal_seen.borrow().first(), Some(&false), "the frame after the close sees no modal layer");
    fixture.idle(2);
    assert_eq!(*below.borrow(), "x", "the typing of the frame after the close reached the opener's field");
}

/// The unsaved question for three documents, opened with its Save held, on a host shown each pass.
fn held_question() -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = running(&host);
    host.borrow_mut().open(HostedUnsavedChangesDialog::new(UnsavedChangesDialog::new(CloseScope::Close, "poster.psd").remaining(3)).held_ok());
    fixture.idle(6);
    (host, fixture)
}

/// Runs `with` on the host's open unsaved question.
fn with_question<T>(host: &Rc<RefCell<DialogHost>>, with: impl FnOnce(&mut HostedUnsavedChangesDialog) -> T) -> T {
    with(host.borrow_mut().get_mut::<HostedUnsavedChangesDialog>().expect("the question is open"))
}

/// Whether Save, Don't Save, Cancel and the "Apply to All" box are each reported disabled.
fn replies_disabled(fixture: &Fixture) -> [bool; 4] {
    let (words, cancel) = (craft_ui::dialog::DialogWords::default(), craft_ui::runtime::words::CommonWords::default().cancel);
    [&words.unsaved_save, &words.unsaved_dont_save, &cancel, &words.unsaved_apply_to_all].map(|label| {
        let target = fixture.by_label(label.as_str()).unwrap_or_else(|| panic!("{} shows", label.as_str()));
        fixture.tree().is_disabled_key(target.node)
    })
}

/// The unsaved question's reply `label` picks from its words, found on screen.
fn reply(fixture: &Fixture, label: impl FnOnce(&craft_ui::dialog::DialogWords) -> &Label) -> craft_ui::testing::Target {
    let words = craft_ui::dialog::DialogWords::default();
    let label = label(&words).as_str();
    fixture.by_label(label).unwrap_or_else(|| panic!("{label} shows"))
}

/// Enter and the Don't Save chord answer nothing and file nothing: the question stays open.
fn keys_answer_nothing(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture, when: &str) {
    for (key, mods) in [(egui::Key::Enter, Modifiers::NONE), (egui::Key::D, Modifiers::COMMAND)] {
        fixture.key(key, mods).idle(4);
        assert!(host.borrow_mut().take::<HostedUnsavedChangesDialog>().is_none(), "{when}: {mods:?}+{key:?} answers nothing");
        assert!(host.borrow().is_open::<HostedUnsavedChangesDialog>(), "{when}: {mods:?}+{key:?} leaves the question open");
        assert_eq!(with_question(host, |question| question.take_ok()), None, "{when}: {mods:?}+{key:?} files nothing");
    }
}

/// A held Save files its answer for the app and keeps the question open with every answer and the "Apply to All" box
/// off, so no key answers twice; withdrawing it or refusing it turns them on again, and accepting it closes the
/// question with Save. A save the dialog did not start (`hold`) turns them off with nothing filed, while Escape still
/// answers Cancel. Don't Save is not held.
#[trial]
fn a_held_save_keeps_the_question_open_with_its_answers_off_until_the_app_answers() {
    let (host, mut fixture) = held_question();
    assert_eq!(replies_disabled(&fixture), [false; 4], "a fresh held question has every answer on");
    let save = reply(&fixture, |words| &words.unsaved_save);
    fixture.click(&save).idle(4);
    assert_eq!(with_question(&host, |question| question.take_ok()).map(|answer| answer.answer), Some(CloseAnswer::Save), "Save files its answer");
    assert_eq!(with_question(&host, |question| question.take_ok()), None, "the filed answer is handed out once");
    assert!(host.borrow_mut().take::<HostedUnsavedChangesDialog>().is_none(), "a held Save gives the host no result");
    assert!(host.borrow().is_open::<HostedUnsavedChangesDialog>(), "the question stays open while its Save waits");
    assert_eq!(replies_disabled(&fixture), [true; 4], "every answer and the box are off while Save waits");
    keys_answer_nothing(&host, &mut fixture, "while Save waits");
    with_question(&host, HostedUnsavedChangesDialog::withdraw_ok);
    fixture.idle(2);
    assert_eq!(replies_disabled(&fixture), [false; 4], "a withdrawn Save turns every answer on again");

    let (host, mut fixture) = held_question();
    with_question(&host, |question| question.hold(true));
    fixture.idle(2);
    assert_eq!(replies_disabled(&fixture), [true; 4], "a save the dialog did not start turns every answer off");
    keys_answer_nothing(&host, &mut fixture, "while the app saves");
    let ctx = fixture.ctx().clone();
    assert_eq!(with_question(&host, |question| question.confirm(&ctx)), None, "a programmatic OK answers nothing while the app saves");
    assert_eq!(with_question(&host, |question| question.held_state()), None, "nothing is filed for a save the dialog did not start");
    with_question(&host, |question| question.hold(false));
    fixture.idle(2);
    assert_eq!(replies_disabled(&fixture), [false; 4], "the app's save ended: every answer is on again");
    with_question(&host, |question| question.hold(true));
    fixture.idle(2);
    fixture.key(egui::Key::Escape, Modifiers::NONE).idle(4);
    assert_eq!(unsaved_answer(&host), Some(CloseAnswer::Cancel), "Escape answers Cancel while the answers are off");

    let (host, mut fixture) = held_question();
    let save = reply(&fixture, |words| &words.unsaved_save);
    fixture.click(&save).idle(4);
    let reason = "The disk is full.";
    with_question(&host, |question| {
        assert!(question.take_ok().is_some(), "Save filed its answer");
        question.answer_ok(Err(Label::from(reason)));
    });
    fixture.idle(4);
    assert!(fixture.texts().iter().any(|run| run.text.contains(reason)), "the refusal shows under the message");
    assert_eq!(replies_disabled(&fixture), [false; 4], "a refused Save turns every answer on again");
    let save = reply(&fixture, |words| &words.unsaved_save);
    fixture.click(&save).idle(4);
    assert_eq!(with_question(&host, |question| question.take_ok()).map(|answer| answer.answer), Some(CloseAnswer::Save), "Save files again");
    with_question(&host, |question| question.answer_ok(Ok(())));
    fixture.idle(4);
    assert!(!host.borrow().is_open::<HostedUnsavedChangesDialog>(), "an accepted Save closes the question");
    assert_eq!(unsaved_answer(&host), Some(CloseAnswer::Save), "the accepted Save is the question's answer");

    let (host, mut fixture) = held_question();
    let dont_save = reply(&fixture, |words| &words.unsaved_dont_save);
    fixture.click(&dont_save).idle(4);
    assert_eq!(unsaved_answer(&host), Some(CloseAnswer::DontSave), "Don't Save answers at once on a held question");
}

/// An app's own egui text field in a modeless resizable dialog keeps the focus and takes the typing in a frame that
/// measures the body again, here because the least size the dialog may be resized to changes for that frame.
#[trial]
fn an_app_field_keeps_its_focus_while_the_dialog_measures_its_body() {
    const LEAST: f32 = 384.0;
    let least = Rc::new(Cell::new(LEAST));
    let text = Rc::new(RefCell::new(String::new()));
    let field = Rc::new(Cell::new(None));
    let measures = Rc::new(Cell::new(0_usize));
    let (width, typed, shown, runs) = (Rc::clone(&least), Rc::clone(&text), Rc::clone(&field), Rc::clone(&measures));
    let mut fixture = Fixture::new(move |ui| {
        let mut open = true;
        let min = vec2(width.get(), 0.0);
        Dialog::new("Tool options").opened(Bind::bound(&mut open)).modeless().resizable(true).overlay(|overlay| overlay.min_size(min)).show(
            ui,
            |ui, _| {
                let response = ui.add(egui::TextEdit::singleline(&mut *typed.borrow_mut()));
                if ui.is_sizing_pass() {
                    runs.set(runs.get() + 1);
                } else {
                    shown.set(Some((response.id, response.rect)));
                }
            },
        );
    });
    fixture.settle();
    let Some((id, rect)) = field.get() else { panic!("the body shows the app's field") };
    fixture.click_at(rect.center()).settle();
    assert_eq!(fixture.focused(), Some(id), "the click focuses the field");
    for (now, key) in [(LEAST + 1.0, "a"), (LEAST, "b")] {
        measures.set(0);
        least.set(now);
        fixture.frame(vec![egui::Event::Text(key.into())]);
        assert!(measures.get() > 0, "the frame measures the body again");
        assert_eq!(fixture.focused(), Some(id), "the measuring run leaves the field its focus");
    }
    fixture.settle();
    assert_eq!(*text.borrow(), "ab", "the field takes each key once, in the run that shows it");
}

/// Escape closes a modeless dialog with a footer while the focus is in it; with the focus on a control outside, the
/// dialog stays open and leaves the Escape to the window.
#[trial]
fn escape_closes_a_modeless_dialog_only_while_the_focus_is_in_it() {
    use craft_ui::buttons::Button;
    use craft_ui::choice::Checkbox;
    use craft_ui::runtime::keys::{Intent, with_window_intents};
    use craft_ui::testing::focus::AccessActionKind;
    const OUTSIDE: &str = "Outside";
    const SNAP: &str = "Snap";
    let open = Rc::new(Cell::new(true));
    let window_cancels = Rc::new(Cell::new(0_usize));
    let (shown, cancels) = (Rc::clone(&open), Rc::clone(&window_cancels));
    let mut fixture = Fixture::new(move |ui| {
        Button::new(OUTSIDE).show(ui);
        let mut now = shown.get();
        Dialog::new("Tool options").opened(Bind::bound(&mut now)).buttons([FooterButton::new(FOLDER_CANCEL, DialogRole::Cancel)]).modeless().show(
            ui,
            |ui, _| {
                Checkbox::new(Bind::kept()).label(SNAP).show(ui);
            },
        );
        shown.set(now);
        if with_window_intents(ui.ctx(), false, |intents| intents.take(Intent::Cancel)) {
            cancels.set(cancels.get() + 1);
        }
    });
    fixture.settle();
    // A press on a button or a check box moves no focus (their sense holds no `TAKE_FOCUS`): the focus is given as
    // assistive technology and the keyboard give it.
    let outside = fixture.by_label(OUTSIDE).expect("the outside control shows");
    fixture.access(AccessActionKind::Focus, &outside).idle(2);
    assert_eq!(fixture.tree().focused_key(), outside.node, "the outside control has the focus");
    window_cancels.set(0);
    fixture.key(egui::Key::Escape, Modifiers::NONE).idle(4);
    assert!(open.get() && !fixture.by_role(Role::DIALOG).is_empty(), "Escape outside the dialog leaves it open");
    assert!(window_cancels.get() > 0, "the dialog leaves the window its Escape");

    let snap = fixture.by_label(SNAP).expect("the dialog's check box shows");
    fixture.access(AccessActionKind::Focus, &snap).idle(2);
    assert_eq!(fixture.tree().focused_key(), snap.node, "the dialog's check box has the focus");
    window_cancels.set(0);
    fixture.key(egui::Key::Escape, Modifiers::NONE).idle(4);
    assert!(!open.get(), "Escape in the dialog closes it");
    assert_eq!(window_cancels.get(), 0, "the dialog takes the Escape that closes it");
}

/// Where a list that selects several rows stands in [`one_escape_closes_the_layer_over_a_list_that_selects_several_rows`].
#[derive(Clone, Copy, Debug)]
enum Around {
    Popover { cancel: craft_behavior::CancelRule },
    Modal,
    Modeless { holds_edits: bool },
    Window,
}

/// One Escape closes a popover, a modal dialog or a modeless dialog that holds its edits until OK while a list that
/// selects several rows has the focus in it, and the selected row stays selected. In a popover with `ClearThenClose`,
/// in another modeless dialog, and outside a layer, the first Escape empties the selection and closes nothing.
#[trial]
fn one_escape_closes_the_layer_over_a_list_that_selects_several_rows() {
    use craft_behavior::{CancelRule, Selection, SelectionModel as _, keyed};
    use craft_ui::contract::{CollectionEvent, SelectMode, ShowCollection as _};
    use craft_ui::list::{List, ListRow};
    const ROWS: [&str; 3] = ["Red", "Green", "Blue"];
    let held = |selection: &Selection<usize>| (0..ROWS.len()).filter(|key| selection.contains(key)).collect::<Vec<_>>();
    let cases: [(Around, bool, &[usize]); _] = [
        (Around::Popover { cancel: CancelRule::Close }, false, &[1]),
        (Around::Popover { cancel: CancelRule::ClearThenClose }, true, &[]),
        (Around::Modal, false, &[1]),
        (Around::Modeless { holds_edits: true }, false, &[1]),
        (Around::Modeless { holds_edits: false }, true, &[]),
        (Around::Window, true, &[]),
    ];
    for (around, stays_open, still_selected) in cases {
        let open = Rc::new(Cell::new(true));
        let selection = Rc::new(RefCell::new(Selection::<usize>::default()));
        let (shown, kept) = (Rc::clone(&open), Rc::clone(&selection));
        let mut fixture = Fixture::new(move |ui| {
            let rows = |ui: &mut Ui| {
                let keys = [0_usize, 1, 2];
                let source = keyed(&keys, |key: &usize| *key);
                let given = kept.borrow().clone();
                let list = List::new("Swatches").select(SelectMode::Multi).selection(Bind::given(given));
                let out = list.show_items(ui, &source, &mut |key, _| ListRow::new(ROWS[*key]));
                for event in out.events {
                    if let CollectionEvent::Selection { change, .. } = event {
                        kept.borrow_mut().apply(change);
                    }
                }
            };
            let mut now = shown.get();
            match around {
                Around::Popover { cancel } => {
                    Popover::new("Colors", Bind::bound(&mut now))
                        .at_point(Pos2::new(40.0, 40.0))
                        .overlay(|mut overlay| {
                            overlay.focus = overlay.focus.cancel(cancel);
                            overlay
                        })
                        .show(ui, |ui, _| rows(ui));
                }
                Around::Modal => {
                    Dialog::new("Colors").opened(Bind::bound(&mut now)).show(ui, |ui, _| rows(ui));
                }
                Around::Modeless { holds_edits } => {
                    let cancel = FooterButton::new(FOLDER_CANCEL, DialogRole::Cancel);
                    let dialog = Dialog::new("Colors").opened(Bind::bound(&mut now)).buttons([cancel]).modeless();
                    dialog.holds_edits(holds_edits).show(ui, |ui, _| rows(ui));
                }
                Around::Window => rows(ui),
            }
            shown.set(now);
        });
        fixture.room(vec2(600.0, 400.0)).settle();
        let row = fixture.by_label(ROWS[1]).expect("the list shows its second row");
        fixture.click(&row).settle();
        assert_eq!(held(&selection.borrow()), [1], "{around:?}: a click selects the row");

        fixture.key(egui::Key::Escape, Modifiers::NONE).settle();
        assert_eq!(open.get(), stays_open, "{around:?}: whether the layer stays open");
        assert_eq!(held(&selection.borrow()), still_selected, "{around:?}: the rows that stay selected");
    }
}

/// What an Escape pressed while nothing has the focus does under a modeless dialog with a footer whose unfocused Escape
/// is `escape`, in a window whose command bound to Escape reads the window's Escape before the dialog runs in the pass,
/// as an app's own UI runs before its framework dialogs: whether the dialog is still open, and how often the command ran.
fn unfocused_escape_under_a_modeless_dialog(escape: UnfocusedEscape) -> (bool, usize) {
    use craft_ui::runtime::keys::{Intent, with_window_intents};
    let open = Rc::new(Cell::new(true));
    let commands = Rc::new(Cell::new(0_usize));
    let (shown, ran) = (Rc::clone(&open), Rc::clone(&commands));
    let mut fixture = Fixture::new(move |ui| {
        if with_window_intents(ui.ctx(), false, |intents| intents.take(Intent::Cancel)) {
            ran.set(ran.get() + 1);
        }
        let mut now = shown.get();
        Dialog::new("Autosave copies")
            .opened(Bind::bound(&mut now))
            .buttons([FooterButton::new(FOLDER_CANCEL, DialogRole::Cancel)])
            .modeless()
            .unfocused_escape(escape)
            .show(ui, |ui, _| {
                Text::new("A copy of the last session's work was kept.").show(ui);
            });
        shown.set(now);
    });
    fixture.settle();
    assert!(fixture.focused().is_none(), "nothing has the focus");
    commands.set(0);
    fixture.key(egui::Key::Escape, Modifiers::NONE).idle(4);
    (open.get(), commands.get())
}

/// With nothing focused, a modeless dialog on top that takes the window's Escape (`UnfocusedEscape::Layer`) closes on
/// it, and the window's command bound to Escape does not run, though it reads the Escape earlier in the pass; by
/// default the command takes it and the dialog stays open (production TextureCraft's
/// an_interrupted_runs_copies_are_offered_until_answered).
#[trial]
fn a_modeless_dialog_that_takes_the_unfocused_escape_closes_before_a_window_command() {
    let (open, ran) = unfocused_escape_under_a_modeless_dialog(UnfocusedEscape::Window);
    assert!(open, "by default the dialog leaves the unfocused Escape to the window");
    assert!(ran > 0, "by default the window's command takes it");
    let (open, ran) = unfocused_escape_under_a_modeless_dialog(UnfocusedEscape::Layer);
    assert!(!open, "the dialog takes the Escape and closes");
    assert_eq!(ran, 0, "the window's command bound to Escape does not run");
}

/// What Escape in a modeless dialog's name field, clicked into, does with the dialog's `escape_leaves_fields` on or
/// off and with or without typing: whether the first Escape left the dialog open, whether the field still has the
/// focus after it, the name the field left, and whether the second Escape closed the dialog.
fn escape_in_a_modeless_dialogs_field(leaves: bool, typing: &str) -> (bool, bool, String, bool) {
    const NAME: &str = "Name";
    let open = Rc::new(Cell::new(true));
    let name = Rc::new(RefCell::new(String::from("kept")));
    let (shown, bound) = (Rc::clone(&open), Rc::clone(&name));
    let mut fixture = Fixture::new(move |ui| {
        let mut now = shown.get();
        Dialog::new("Tool options")
            .opened(Bind::bound(&mut now))
            .buttons([FooterButton::new(FOLDER_CANCEL, DialogRole::Cancel)])
            .modeless()
            .escape_leaves_fields(leaves)
            .show(ui, |ui, _| {
                TextField::new(NAME, Bind::bound(&mut *bound.borrow_mut())).show(ui);
            });
        shown.set(now);
    });
    fixture.settle();
    let field = fixture.by_label(NAME).expect("the dialog's field shows");
    fixture.click(&field).settle();
    assert_eq!(fixture.tree().focused_key(), field.node, "the field has the focus");
    if !typing.is_empty() {
        fixture.type_text(typing).settle();
    }
    fixture.key(egui::Key::Escape, Modifiers::NONE).settle();
    let open_after_one = open.get();
    let field_focused = fixture.by_label(NAME).is_some_and(|now| fixture.tree().focused_key() == now.node);
    let left = name.borrow().clone();
    fixture.key(egui::Key::Escape, Modifiers::NONE).settle();
    (open_after_one, field_focused, left, !open.get())
}

/// A dialog whose fields Escape leaves first (`Dialog::escape_leaves_fields`): Escape in a focused field reverts its
/// typing, takes the focus from it and keeps the dialog open, and the next Escape closes the dialog, as a tool window's
/// fields are stepped out of. Without the opt-in, a modeless dialog's field keeps the focus and Escape with no typing
/// closes the dialog at once.
#[trial]
fn escape_in_a_field_of_a_dialog_whose_fields_escape_leaves_leaves_the_field_and_the_next_closes_it() {
    for typing in ["", "typed"] {
        let (open, focused, left, closed) = escape_in_a_modeless_dialogs_field(true, typing);
        assert!(open, "the first Escape keeps the dialog open ({typing:?} typed)");
        assert!(!focused, "the first Escape takes the focus from the field ({typing:?} typed)");
        assert_eq!(left, "kept", "the typing is reverted ({typing:?} typed)");
        assert!(closed, "the second Escape closes the dialog ({typing:?} typed)");
    }
    let (open, ..) = escape_in_a_modeless_dialogs_field(false, "");
    assert!(!open, "without the opt-in an Escape the field does not take closes the dialog");
}

/// In a dialog whose fields Escape leaves first, a field in a list row's cell is left as any other field: Escape, with
/// nothing typed too, takes the focus from the field without handing it to the row, so the dialog stays open, and the
/// next Escape closes the dialog. Returning focus to the row would leave the list holding the keyboard.
#[trial]
fn escape_in_a_row_field_of_a_dialog_whose_fields_escape_leaves_leaves_the_field_not_to_the_row() {
    use craft_behavior::{ColumnKey, ColumnWidth, keyed};
    use craft_ui::contract::{ColumnSpec, ShowCollection as _};
    use craft_ui::list::ListRow;
    use craft_ui::table::Table;
    const FILE: ColumnKey = ColumnKey::new("file");
    const FIELD: &str = "File name";
    for typing in ["", "typed"] {
        let open = Rc::new(Cell::new(true));
        let shown = Rc::clone(&open);
        let mut fixture = Fixture::new(move |ui| {
            let mut now = shown.get();
            Dialog::new("Export")
                .opened(Bind::bound(&mut now))
                .buttons([FooterButton::new(FOLDER_CANCEL, DialogRole::Cancel)])
                .modeless()
                .escape_leaves_fields(true)
                .show(ui, |ui, _| {
                    let keys = [0_usize];
                    let source = keyed(&keys, |key: &usize| *key);
                    let columns = vec![ColumnSpec::new(FILE, "File", ColumnWidth::fill(1.0))];
                    // The dialog's body scrolls along the rows, so the table takes its natural height (16.3).
                    Table::<usize>::new("Outputs", columns).natural_height(true).show_items(ui, &source, &mut |_, icx| {
                        let field = TextField::new(FIELD, Bind::given("base".to_owned()));
                        ListRow::new("Output").cells(icx.cells()).cell_field(FILE, field, |_| {})
                    });
                });
            shown.set(now);
        });
        fixture.settle();
        let field = fixture.by_label(FIELD).expect("the row's field shows");
        fixture.click(&field).settle();
        assert_eq!(fixture.tree().focused_key(), field.node, "the field has the focus ({typing:?} typed)");
        if !typing.is_empty() {
            fixture.type_text(typing).settle();
        }
        fixture.key(egui::Key::Escape, Modifiers::NONE).settle();
        assert!(open.get(), "the first Escape keeps the dialog open ({typing:?} typed)");
        assert_eq!(fixture.focused(), None, "the first Escape leaves the field and gives the focus to nothing, not the row ({typing:?} typed)");
        fixture.key(egui::Key::Escape, Modifiers::NONE).settle();
        assert!(!open.get(), "the second Escape closes the dialog ({typing:?} typed)");
    }
}

/// The accepting button of [`FolderChoice`].
const FOLDER_START: &str = "Start";
/// The cancelling button of [`FolderChoice`] and of the modeless dialog's footer.
const FOLDER_CANCEL: &str = "Cancel";
/// The button that opens [`FolderChoice`].
const FOLDER_OPENER: &str = "Choose Folders…";

/// A hosted dialog with an accepting and a cancelling button and no field.
struct FolderChoice {
    open: bool,
}

impl StackDialog for FolderChoice {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("folder-choice")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let shown = Dialog::new("Sync settings")
            .opened(Bind::bound(&mut self.open))
            .buttons([FooterButton::new(FOLDER_START, DialogRole::Accept), FooterButton::new(FOLDER_CANCEL, DialogRole::Cancel)])
            .show(ui, |ui, _| {
                Text::new("Pick the folders to sync.").show(ui);
            });
        shown.output.closed.map(|_| DialogResult::Cancel)
    }
}

/// A dialog the host opens from a focused button takes the focus, keeps it inside on Tab, and gives it back to the
/// button when it closes, by Escape or by its Cancel.
#[trial]
fn a_dialog_the_host_opens_returns_the_focus_to_its_opener() {
    use craft_ui::buttons::Button;
    use craft_ui::testing::focus::AccessActionKind;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        if craft_ui::contract::clicked(&Button::new(FOLDER_OPENER).show(ui)) {
            let _ = host.open_unless_open(FolderChoice { open: true });
        }
        host.run(ui);
    });
    fixture.settle();
    let opener = fixture.by_label(FOLDER_OPENER).expect("the opener shows");
    // Any control of the dialog counts, its title bar's close button too: the focused node lies below the dialog's node.
    let inside = |fixture: &Fixture| {
        let tree = fixture.tree();
        let dialogs: Vec<_> = fixture.by_role(Role::DIALOG).into_iter().map(|dialog| dialog.node).collect();
        let mut at = tree.parent_of_key(tree.focused_key());
        while let Some(key) = at {
            if dialogs.contains(&key) {
                return true;
            }
            at = tree.parent_of_key(key);
        }
        false
    };
    for by_cancel in [false, true] {
        // A press on a button moves no focus (its sense holds no `TAKE_FOCUS`): the opener takes the focus as assistive
        // technology and the keyboard give it, and Enter opens the dialog from it.
        fixture.access(AccessActionKind::Focus, &opener).idle(2);
        assert_eq!(fixture.tree().focused_key(), opener.node, "by_cancel {by_cancel}: the opener has the focus");
        fixture.key(egui::Key::Enter, Modifiers::NONE).settle();
        assert!(host.borrow().is_open::<FolderChoice>(), "by_cancel {by_cancel}: Enter on the opener opens the dialog");
        assert!(inside(&fixture), "by_cancel {by_cancel}: a control inside the dialog has the focus");
        fixture.key(egui::Key::Tab, Modifiers::NONE).idle(2);
        assert!(inside(&fixture), "by_cancel {by_cancel}: Tab keeps the focus inside the dialog");
        if by_cancel {
            let cancel = fixture.by_label(FOLDER_CANCEL).expect("Cancel shows");
            fixture.click(&cancel).settle();
        } else {
            fixture.key(egui::Key::Escape, Modifiers::NONE).settle();
        }
        assert!(!host.borrow().is_open::<FolderChoice>(), "by_cancel {by_cancel}: the dialog closes");
        assert_eq!(fixture.tree().focused_key(), opener.node, "by_cancel {by_cancel}: the opener has the focus again");
    }
}

/// The room between a prompt's message and its paragraph under the root value `look`, and the row gap.
fn prompt_paragraph_gap(look: craft_ui::dialog::PromptLook) -> (f32, f32) {
    let row = Rc::new(Cell::new(0.0));
    let seen = Rc::clone(&row);
    let mut fixture = Fixture::new(move |ui| {
        seen.set(craft_ui::runtime::env::Env::of(ui).tokens.tokens().space.gap.row);
        Prompt::new("Replace the file?", "A file with this name exists.")
            .paragraph("Replacing it overwrites its contents.")
            .answers([FooterButton::new("Replace", DialogRole::Accept)])
            .show(ui);
    });
    fixture.root_value(look).room(vec2(1200.0, 800.0)).idle(6);
    let rect = |text: &str| fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect).unwrap_or_else(|| panic!("{text} shows"));
    (rect("Replacing it overwrites its contents.").top() - rect("A file with this name exists.").bottom(), row.get())
}

/// A prompt's message and paragraphs stand a row apart under the default dialog look, and further apart in a message
/// box (`PromptLook::Message`, FilmCraft's).
#[trial]
fn a_prompts_paragraphs_stand_a_row_apart_unless_the_prompt_is_a_message_box() {
    use craft_ui::dialog::PromptLook;
    let (dialog, row) = prompt_paragraph_gap(PromptLook::Dialog);
    let (message, _) = prompt_paragraph_gap(PromptLook::Message);
    assert!((dialog - row).abs() < 0.5, "the dialog look's paragraph stands a row ({row}) below the message: {dialog}");
    assert!(message > dialog + 0.5, "a message box sets its paragraph further off: {message} against {dialog}");
}

/// A dialog given a least width in points (`LeastWidth::Points`) is that wide inside its padding, whatever its content.
#[trial]
fn a_dialog_takes_a_least_width_in_points() {
    use craft_ui::contract::LeastWidth;
    let width = |least: Option<LeastWidth>| {
        let mut fixture = Fixture::new(move |ui| {
            let mut open = true;
            let dialog = Dialog::new("Rename").opened(Bind::bound(&mut open));
            let dialog = match least {
                Some(least) => dialog.least_width(least),
                None => dialog,
            };
            dialog.show(ui, |ui, _| {
                Text::new("Name").show(ui);
            });
        });
        fixture.settle();
        fixture.by_role(craft_ui::contract::Role::DIALOG).first().map(|d| d.rect.width()).expect("the dialog is shown")
    };
    let wide = width(Some(LeastWidth::Points(600)));
    assert!((600.0..640.0).contains(&wide), "600 points inside the padding: {wide}");
    assert!(width(None) < 600.0, "the default least is narrower: {}", width(None));
}

/// The dialog's rect, its title's and its first body text's, with the app's `DialogHeaderLook` when `look` names one.
fn header_rects(look: Option<craft_ui::dialog::DialogHeaderLook>) -> (Rect, Rect, Rect) {
    let mut fixture = Fixture::new(|ui| {
        let mut open = true;
        Dialog::new("Paste Attributes").opened(Bind::bound(&mut open)).buttons([FooterButton::new("OK", DialogRole::Accept)]).show(ui, |ui, _| {
            Text::new("Video Attributes").show(ui);
        });
    });
    if let Some(look) = look {
        fixture.root_value(look);
    }
    fixture.settle();
    let dialog = fixture.by_role(craft_ui::contract::Role::DIALOG).first().map(|d| d.rect).expect("the dialog is shown");
    let title = fixture.by_role(craft_ui::contract::Role::HEADING).first().map(|d| d.rect).expect("the title is shown");
    let body = fixture.by_label("Video Attributes").expect("the body text").rect;
    (dialog, title, body)
}

/// FilmCraft's title bar (`DialogHeaderLook::Band`): the title row as high as the ruled one's, and the body nearer the
/// dialog's top than under the default ruled title row.
#[trial]
fn a_band_header_is_tighter_than_the_ruled_one() {
    let (dialog, title, body) = header_rects(None);
    let (band_dialog, band_title, band_body) = header_rects(Some(craft_ui::dialog::DialogHeaderLook::Band));
    let ruled_gap = body.top() - dialog.top();
    let band_gap = band_body.top() - band_dialog.top();
    assert!((band_title.height() - title.height()).abs() < 0.5, "the title rows are as high: {band_title:?} against {title:?}");
    assert!(band_gap < ruled_gap, "the body stands nearer the top: {band_gap} against {ruled_gap}");
    assert!(band_title.center().y < band_body.top(), "the title stands over the body: {band_title:?} {band_body:?}");
}

/// PhotoCraft's flat title strip (`DialogHeaderLook::Flat`): the title nearer the dialog's top than under the ruled
/// row, on the close square's centre line, and the close square in the top end corner, while the body stays put.
#[trial]
fn a_flat_header_sets_the_close_square_in_the_corner() {
    let (dialog, title, body) = header_rects(None);
    let mut fixture = Fixture::new(|ui| {
        let mut open = true;
        Dialog::new("Paste Attributes").opened(Bind::bound(&mut open)).buttons([FooterButton::new("OK", DialogRole::Accept)]).show(ui, |ui, _| {
            Text::new("Video Attributes").show(ui);
        });
    });
    fixture.root_value(craft_ui::dialog::DialogHeaderLook::Flat);
    fixture.settle();
    let flat_dialog = fixture.by_role(craft_ui::contract::Role::DIALOG).first().map(|d| d.rect).expect("the dialog is shown");
    let flat_title = fixture.by_role(craft_ui::contract::Role::HEADING).first().map(|d| d.rect).expect("the title is shown");
    let flat_body = fixture.by_label("Video Attributes").expect("the body text").rect;
    let close = fixture.by_label("Close").expect("the close square").rect;
    assert!(flat_title.top() - flat_dialog.top() < title.top() - dialog.top(), "the title stands nearer the top: {flat_title:?} against {title:?}");
    assert!((close.center().y - flat_title.center().y).abs() < 1.0, "the title is on the close square's centre line: {flat_title:?} {close:?}");
    assert!(
        close.top() - flat_dialog.top() < 1.5 && flat_dialog.right() - close.right() < 1.5,
        "the close square is in the corner: {close:?} in {flat_dialog:?}"
    );
    assert!((close.width() - close.height()).abs() < 0.5, "the close square is square: {close:?}");
    assert!(flat_body.top() - flat_dialog.top() <= body.top() - dialog.top() + 0.5, "the body stays put: {flat_body:?} against {body:?}");
}

/// The rects of a Save / Don't Save / Cancel dialog's buttons on Linux and the dialog's, with the app's
/// `DialogFooterLook` when `look` names one, and the variants its buttons show.
fn start_footer(look: Option<craft_ui::sections::DialogFooterLook>) -> (Rect, [Rect; 3], Vec<craft_theme::Variant>) {
    let mut fixture = Fixture::new(|ui| {
        let mut open = true;
        Dialog::new("Save Project")
            .opened(Bind::bound(&mut open))
            .buttons([
                FooterButton::new("Save", DialogRole::Accept),
                FooterButton::new("Don't Save", DialogRole::Alternate),
                FooterButton::new("Cancel", DialogRole::Cancel),
            ])
            .show(ui, |ui, _| {
                Text::new("Save changes to the project before closing?").show(ui);
            });
    });
    if let Some(look) = look {
        fixture.root_value(look);
    }
    fixture.os(Os::Linux);
    fixture.settle();
    let rect = |name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("{name} button")).rect;
    let dialog = fixture.by_role(craft_ui::contract::Role::DIALOG).first().map(|d| d.rect).expect("the dialog is shown");
    let variants = fixture.styles_of(std::any::type_name::<craft_ui::buttons::Button<'static>>()).iter().map(|style| style.variant).collect();
    (dialog, [rect("Cancel"), rect("Don't Save"), rect("Save")], variants)
}

/// By default a dialog's buttons stand at the end edge in the platform's order, the accepting one accented.
#[trial]
fn a_dialog_footer_stands_at_the_end_edge_by_default() {
    let (dialog, [cancel, dont, save], variants) = start_footer(None);
    assert!(dont.left() < cancel.left() && cancel.left() < save.left(), "Don't Save, Cancel, Save on Linux: {dont:?} {cancel:?} {save:?}");
    assert!(dialog.right() - save.right() < 20.0, "Save at the end edge: {save:?} in {dialog:?}");
    assert!(variants.contains(&craft_theme::Variant::PRIMARY), "Save is accented: {variants:?}");
}

/// FilmCraft's footer (`DialogFooterLook::Start`): Cancel, Don't Save, Save from the start edge, Save in the look of the
/// others.
#[trial]
fn a_start_footer_stands_cancel_first_at_the_start_edge() {
    let (dialog, [cancel, dont, save], variants) = start_footer(Some(craft_ui::sections::DialogFooterLook::Start));
    assert!(cancel.left() < dont.left() && dont.left() < save.left(), "Cancel, Don't Save, Save: {cancel:?} {dont:?} {save:?}");
    assert!(cancel.left() - dialog.left() < 20.0, "Cancel at the start edge: {cancel:?} in {dialog:?}");
    assert!(dialog.right() - save.right() > 40.0, "the row leaves the end edge: {save:?} in {dialog:?}");
    assert!(!variants.contains(&craft_theme::Variant::PRIMARY), "no accented button: {variants:?}");
}

/// FilmCraft's end-edge footer (`DialogFooterLook::End`): Cancel, Don't Save, Save in the start order, at the end edge,
/// Save accented.
#[trial]
fn an_end_footer_stands_the_start_order_at_the_end_edge() {
    let (dialog, [cancel, dont, save], variants) = start_footer(Some(craft_ui::sections::DialogFooterLook::End));
    assert!(cancel.left() < dont.left() && dont.left() < save.left(), "Cancel, Don't Save, Save: {cancel:?} {dont:?} {save:?}");
    assert!(dialog.right() - save.right() < 20.0, "Save at the end edge: {save:?} in {dialog:?}");
    assert!(variants.contains(&craft_theme::Variant::PRIMARY), "Save is accented: {variants:?}");
}

/// A footer that orders by start places stands its buttons by them under `DialogFooterLook::End` too: OK, then Cancel.
#[trial]
fn an_end_footer_keeps_the_start_places() {
    let mut fixture = Fixture::new(|ui| {
        let mut open = true;
        Dialog::new("Export Frame")
            .opened(Bind::bound(&mut open))
            .buttons([FooterButton::new("Cancel", DialogRole::Cancel).start_place(1), FooterButton::new("OK", DialogRole::Accept).start_place(0)])
            .show(ui, |ui, _| {
                Text::new("A body wide enough to leave room before the buttons at the end edge.").show(ui);
            });
    });
    fixture.root_value(craft_ui::sections::DialogFooterLook::End);
    fixture.os(Os::Windows);
    fixture.settle();
    assert_eq!(left_to_right(&fixture, &["Cancel", "OK"]), ["OK", "Cancel"], "OK, then Cancel, on every OS");
}

/// `DialogHost::key_env` shows the dialogs of one key with their own app values: an end-edge footer in an app whose
/// root stands its footers at the start.
#[trial]
fn a_hosts_key_env_reaches_the_dialogs_of_that_key() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = running(&host);
    fixture.root_value(craft_ui::sections::DialogFooterLook::Start);
    fixture.os(Os::Linux);
    host.borrow_mut().key_env("unsaved", |values| {
        values.set(craft_ui::sections::DialogFooterLook::End);
    });
    host.borrow_mut().open(HostedUnsavedChangesDialog::new(UnsavedChangesDialog::new(CloseScope::Close, "poster.psd").automation_key("unsaved")));
    fixture.idle(6);
    let variants: Vec<craft_theme::Variant> =
        fixture.styles_of(std::any::type_name::<craft_ui::buttons::Button<'static>>()).iter().map(|style| style.variant).collect();
    assert!(variants.contains(&craft_theme::Variant::PRIMARY), "the keyed dialog's Save is accented: {variants:?}");
}

/// An accepted opening that reads its environment during hidden confirmation, returning no answer until ready.
struct ConfirmEnv<const N: usize> {
    look: Option<&'static str>,
    ready: Arc<AtomicBool>,
}

impl<const N: usize> StackDialog for ConfirmEnv<N> {
    type Result = craft_ui::sections::DialogFooterLook;

    fn id(&self) -> DialogId {
        dialog_id("confirm-env")
    }

    fn look_key(&self) -> Option<&str> {
        self.look
    }

    fn show(&mut self, _: &mut Ui, _: &DialogStack) -> Option<DialogResult<Self::Result>> {
        panic!("the earlier opening hides this dialog");
    }

    fn held_state(&self) -> Option<craft_ui::dialog::HeldOk> {
        Some(craft_ui::dialog::HeldOk::Accepted)
    }

    fn confirms_accepted(&self) -> bool {
        true
    }

    fn confirm_in(&mut self, ui: &Ui) -> Option<Self::Result> {
        self.ready.load(Ordering::Relaxed).then(|| craft_ui::runtime::env::Env::of(ui).get::<Self::Result>())
    }
}

/// Hidden confirmation uses the look key, even when the dialog has no command key. Missing keys inherit the caller.
#[trial]
fn hidden_confirmation_inherits_its_key_env() {
    use craft_ui::sections::DialogFooterLook;

    for (look, expected) in [(Some("keyed"), DialogFooterLook::End), (Some("other"), DialogFooterLook::Start), (None, DialogFooterLook::Start)] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = running(&host);
        fixture.root_value(DialogFooterLook::Start);
        host.borrow_mut().key_env("keyed", |values| {
            values.set(DialogFooterLook::End);
        });
        host.borrow_mut().open(Probe::<1>::new("confirm-env"));
        host.borrow_mut().open(ConfirmEnv::<1> { look, ready: Arc::new(AtomicBool::new(true)) });
        fixture.idle(1);
        assert_eq!(host.borrow_mut().take::<ConfirmEnv<1>>(), Some(DialogResult::Ok(expected)), "look key: {look:?}");
        assert!(host.borrow().is_open::<Probe<1>>(), "the earlier opening stays open");
    }
}

/// A confirmation without an answer keeps its opening, allows other openings to finish, and retries in its own env.
#[trial]
fn hidden_confirmation_keeps_its_key_env_when_retried() {
    use craft_ui::sections::DialogFooterLook;

    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = running(&host);
    fixture.root_value(DialogFooterLook::Start);
    host.borrow_mut().key_env("keyed", |values| {
        values.set(DialogFooterLook::End);
    });
    host.borrow_mut().open(Probe::<1>::new("confirm-env"));
    let ready = Arc::new(AtomicBool::new(false));
    host.borrow_mut().open(ConfirmEnv::<1> { look: Some("keyed"), ready: ready.clone() });
    host.borrow_mut().open(ConfirmEnv::<2> { look: None, ready: Arc::new(AtomicBool::new(true)) });
    fixture.idle(1);
    assert_eq!(
        host.borrow_mut().take::<ConfirmEnv<2>>(),
        Some(DialogResult::Ok(DialogFooterLook::Start)),
        "the keyed values do not reach another opening"
    );
    assert!(host.borrow().is_open::<ConfirmEnv<1>>(), "the unanswered opening stays open");
    assert_eq!(host.borrow_mut().take::<ConfirmEnv<1>>(), None, "no answer was stored for the unfinished opening");
    ready.store(true, Ordering::Relaxed);
    fixture.idle(1);
    assert_eq!(host.borrow_mut().take::<ConfirmEnv<1>>(), Some(DialogResult::Ok(DialogFooterLook::End)), "the retry uses the same keyed values");
    assert!(!host.borrow().is_open::<ConfirmEnv<1>>());
}

/// The Data Recovery question answers no command: the control channel lists it with no key, as before apps could set
/// its look apart. `key_env("recovery")` still reaches it through its look key, and without that call it keeps the
/// root's look.
#[trial]
fn the_recovery_question_lists_no_key_and_takes_its_key_env() {
    let accented = |keyed: bool| {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = running(&host);
        fixture.root_value(craft_ui::sections::DialogFooterLook::Start);
        fixture.os(Os::Linux);
        if keyed {
            host.borrow_mut().key_env("recovery", |values| {
                values.set(craft_ui::sections::DialogFooterLook::End);
            });
        }
        host.borrow_mut().open(RecoveryDialog::new(RecoveredDocument::new("poster", "poster.psd", Duration::from_secs(60))));
        fixture.idle(6);
        let listed: Vec<Option<String>> = host.borrow().open_dialogs().into_iter().map(|dialog| dialog.key).collect();
        assert_eq!(listed, [None], "the question is listed with no key");
        let styles = fixture.styles_of(std::any::type_name::<craft_ui::buttons::Button<'static>>());
        styles.iter().any(|style| style.variant == craft_theme::Variant::PRIMARY)
    };
    assert!(!accented(false), "without its key env the question keeps the root's footer");
    assert!(accented(true), "key_env(\"recovery\") reaches the question");
}

/// Under FilmCraft's footer (`DialogFooterLook::Start`) the unsaved question reads Cancel, Don't Save, Save from the
/// start edge on every platform, as its old form dialog did, whatever places its buttons fix.
#[trial]
fn a_start_footer_asks_cancel_dont_save_save() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = running(&host);
        fixture.root_value(craft_ui::sections::DialogFooterLook::Start);
        fixture.os(os);
        host.borrow_mut().open(HostedUnsavedChangesDialog::new(UnsavedChangesDialog::new(CloseScope::Close, "poster.psd")));
        fixture.idle(6);
        let order = left_to_right(&fixture, &["Save", "Don't Save", "Cancel"]);
        assert_eq!(order, ["Cancel", "Don't Save", "Save"], "{os:?}: Cancel, Don't Save, Save");
    }
}

/// The rects of a dialog's footer content ("Import…") and its Cancel and OK, and the dialog's, with the app's
/// `DialogFooterLook` when `look` names one, under an interface that reads in `direction`.
fn leading_footer(look: Option<craft_ui::sections::DialogFooterLook>, direction: Direction) -> (Rect, Rect, Rect, Rect) {
    let mut fixture = Fixture::new(|ui| {
        let mut open = true;
        Dialog::new("Preset Manager")
            .opened(Bind::bound(&mut open))
            .buttons([FooterButton::new("Cancel", DialogRole::Cancel), FooterButton::new("OK", DialogRole::Accept)])
            .footer(|ui, _| {
                craft_ui::buttons::Button::new("Import…").show(ui);
            })
            .show(ui, |ui, _| {
                Text::new("A list of presets wide enough to leave room between the footer's two groups.").show(ui);
            });
    });
    if let Some(look) = look {
        fixture.root_value(look);
    }
    fixture.os(Os::Linux).direction(direction);
    fixture.settle();
    let rect = |name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("{name} button")).rect;
    let dialog = fixture.by_role(craft_ui::contract::Role::DIALOG).first().map(|d| d.rect).expect("the dialog is shown");
    (dialog, rect("Import…"), rect("Cancel"), rect("OK"))
}

/// A dialog's footer content stands at the start edge and its buttons at the end edge, under either footer look.
#[trial]
fn a_dialogs_footer_content_holds_the_start_edge_apart_from_its_buttons() {
    for look in [None, Some(craft_ui::sections::DialogFooterLook::Start)] {
        let (dialog, import, cancel, ok) = leading_footer(look, Direction::Ltr);
        assert!(import.left() - dialog.left() < 20.0, "{look:?}: the content at the start edge: {import:?} in {dialog:?}");
        assert!(dialog.right() - ok.right() < 20.0, "{look:?}: the buttons at the end edge: {ok:?} in {dialog:?}");
        assert!(cancel.left() - import.right() > 40.0, "{look:?}: room between the groups: {import:?} {cancel:?}");
        assert!(dialog.width() < 700.0, "{look:?}: the dialog keeps the width its body asks for: {dialog:?}");
    }
}

/// A push button in a dialog's footer content is as high as the dialog's own buttons and stands on their line, also
/// under a scope's own button height; its width stays its label's. A button of a popover opened there keeps a control's
/// height.
#[trial]
fn a_button_in_a_dialogs_footer_content_is_as_high_as_the_buttons_beside_it() {
    for size in [None, Some(craft_ui::buttons::DialogButtonSize::new(120.0, 40.0))] {
        let mut fixture = Fixture::new(|ui| {
            let (mut open, mut presets) = (true, true);
            Dialog::new("Presets")
                .opened(Bind::bound(&mut open))
                .buttons([FooterButton::new("OK", DialogRole::Accept)])
                .footer(|ui, _| {
                    let opener = craft_ui::buttons::Button::new("In").show(ui);
                    Popover::new("Presets", Bind::bound(&mut presets)).opened_by(&opener.response).show(ui, |ui, _| {
                        craft_ui::buttons::Button::new("Popover").show(ui);
                    });
                })
                .show(ui, |ui, _| {
                    craft_ui::buttons::Button::new("Body").show(ui);
                });
        });
        if let Some(size) = size {
            fixture.root_value(size);
        }
        fixture.settle();
        let rect = |name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("{name} button")).rect;
        let (content, ok, body, popover) = (rect("In"), rect("OK"), rect("Body"), rect("Popover"));
        assert!((content.top() - ok.top()).abs() < 0.5 && (content.bottom() - ok.bottom()).abs() < 0.5, "{size:?}: {content:?} beside {ok:?}");
        assert!(content.width() < ok.width(), "{size:?}: {content:?} beside {ok:?}");
        if size.is_some() {
            assert!(body.height() < ok.height(), "a button of the body keeps a control's height: {body:?}");
            assert!(popover.height() < ok.height(), "and so does one of the popover: {popover:?}");
        }
    }
}

/// Under a right-to-left interface the footer content stands at the right, its start edge, and the buttons at the left.
#[trial]
fn a_dialogs_footer_content_and_buttons_change_edges_under_a_right_to_left_interface() {
    for look in [None, Some(craft_ui::sections::DialogFooterLook::Start)] {
        let (dialog, import, cancel, ok) = leading_footer(look, Direction::Rtl);
        assert!(dialog.right() - import.right() < 20.0, "{look:?}: the content at the start edge: {import:?} in {dialog:?}");
        assert!(cancel.left().min(ok.left()) - dialog.left() < 20.0, "{look:?}: the buttons at the end edge: {cancel:?} {ok:?} in {dialog:?}");
        assert!(import.left() - cancel.right().max(ok.right()) > 40.0, "{look:?}: room between the groups: {import:?} {cancel:?} {ok:?}");
    }
}

/// A dialog that gains and loses a footer button beside its footer content keeps every button inside it, and comes to
/// rest: the room held between the two groups follows what the buttons need now, not the width they had before.
#[trial]
fn a_dialog_that_gains_a_footer_button_beside_its_footer_content_keeps_its_buttons_inside() {
    for os in [Os::Linux, Os::Mac, Os::Windows] {
        let more = Rc::new(Cell::new(false));
        let shown = Rc::clone(&more);
        let mut fixture = Fixture::new(move |ui| {
            let mut open = true;
            let buttons = [
                FooterButton::new("OK", DialogRole::Accept),
                FooterButton::new("Cancel", DialogRole::Cancel),
                FooterButton::new("Refresh Items", DialogRole::Other),
            ];
            let toggle = shown.get().then(|| FooterButton::new("Show Shared Options", DialogRole::Other));
            Dialog::new("Preset Manager")
                .opened(Bind::bound(&mut open))
                .buttons(buttons.into_iter().chain(toggle))
                .footer(|ui, _| {
                    craft_ui::buttons::Button::new("Import…").show(ui);
                })
                .show(ui, |ui, _| {
                    Text::new("Presets").show(ui);
                });
        });
        fixture.os(os).room(vec2(900.0, 700.0)).settle();
        for step in [false, true, false, true] {
            more.set(step);
            fixture.settle();
            let dialog = fixture.by_role(craft_ui::contract::Role::DIALOG).first().map(|d| d.rect).expect("the dialog is shown");
            let labels = ["OK", "Cancel", "Refresh Items"].into_iter().chain(step.then_some("Show Shared Options"));
            for label in labels {
                let button = fixture.by_label(label).unwrap_or_else(|| panic!("{label} button")).rect;
                assert!(dialog.contains_rect(button), "{os:?}, a button more {step}: {label} at {button:?} lies outside the dialog {dialog:?}");
            }
            assert_eq!(fixture.passes(), 1, "{os:?}, a button more {step}: the footer comes to rest");
            assert!(!fixture.repaint_requested(), "{os:?}, a button more {step}: the footer at rest asks for no repaint");
        }
    }
}

/// A message that appears in the footer, on one line or wrapped onto more, leaves each button the size it had, inside
/// the dialog and clear of the message, in a dialog sized from its content and in one of a set size.
#[trial]
fn a_message_in_a_dialogs_footer_leaves_its_buttons_their_size() {
    let short = "The name can't be applied.";
    let long = "This shortcut is already the shortcut of Zoom at the pointer. ".repeat(5);
    for (size, direction) in [None, Some(vec2(800.0, 300.0))].into_iter().flat_map(|size| [(size, Direction::Ltr), (size, Direction::Rtl)]) {
        let message = Rc::new(RefCell::new(String::new()));
        let shown = Rc::clone(&message);
        let mut fixture = Fixture::new(move |ui| {
            let mut open = true;
            let dialog = Dialog::new("Preset Manager")
                .opened(Bind::bound(&mut open))
                .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
                .footer(|ui, _| {
                    let message = shown.borrow().clone();
                    if !message.is_empty() {
                        Notice::new(Tone::Bad, message).layout(NoticeLayout::Inline).show(ui);
                    }
                });
            let dialog = match size {
                Some(size) => dialog.collection_body().resizable(true).overlay(|overlay| overlay.size(size)),
                None => dialog,
            };
            dialog.show(ui, |ui, _| {
                Text::new("Presets").show(ui);
            });
        });
        fixture.os(Os::Linux).direction(direction).room(vec2(900.0, 700.0)).settle();
        let buttons = |fixture: &Fixture| ["OK", "Cancel"].map(|label| fixture.by_label(label).unwrap_or_else(|| panic!("{label} button")).rect);
        let before = buttons(&fixture);
        let mut heights = Vec::new();
        for words in [short, &long] {
            let case = format!("dialog of {size:?}, {direction:?}, {words}");
            words.clone_into(&mut message.borrow_mut());
            fixture.settle();
            let dialog = fixture.by_role(Role::DIALOG).first().map(|d| d.rect).expect("the dialog is shown");
            let text = fixture.texts().iter().find(|run| run.text == words).expect("the message is painted").rect;
            for (button, before) in buttons(&fixture).into_iter().zip(before) {
                let sized = (button.size() - before.size()).length() < 1.0;
                assert!(sized, "{case}: a button went from {before:?} to {button:?}");
                assert!(dialog.contains_rect(button), "{case}: {button:?} lies outside the dialog {dialog:?}");
                assert!(!text.intersects(button), "{case}: {button:?} stands over the message {text:?}");
                let label = fixture.texts().iter().find(|run| button.contains_rect(run.rect)).expect("the button's label is painted");
                assert!(label.clip.contains_rect(label.rect), "{case}: the label at {:?} is cut to {:?}", label.rect, label.clip);
                // In a dialog of a set size the buttons go below a message that leaves them no room on its line.
                let beside = text.top() < button.bottom() && button.top() < text.bottom();
                let below = size.is_some() && words == long && button.top() >= text.bottom();
                assert!(beside || below, "{case}: {button:?} does not stand beside the message {text:?}");
            }
            heights.push(text.height());
        }
        assert!(heights[1] > 1.5 * heights[0], "dialog of {size:?}, {direction:?}: the long message takes more lines: {heights:?}");
    }
}

/// A prompt's `box_width` keeps its content at least that wide in either prompt look.
#[trial]
fn a_prompts_box_width_holds_its_width() {
    for message in [false, true] {
        let width = |box_width: Option<f32>| {
            let mut fixture = Fixture::new(move |ui| {
                let prompt = Prompt::new("Clip Mismatch", "This clip does not match.").answers([FooterButton::new("OK", DialogRole::Accept)]);
                let prompt = match box_width {
                    Some(points) => prompt.box_width(craft_ui::contract::LeastWidth::Points(points as u16)),
                    None => prompt,
                };
                let _ = prompt.show(ui);
            });
            if message {
                fixture.root_value(craft_ui::dialog::PromptLook::Message);
            }
            fixture.room(vec2(1200.0, 800.0)).settle();
            fixture.by_role(craft_ui::contract::Role::DIALOG).first().map(|d| d.rect.width()).expect("the prompt shows")
        };
        let (own, held) = (width(None), width(Some(600.0)));
        assert!(held >= 600.0 && held > own, "message look {message}: {own} then {held}");
    }
}

/// `DialogButtonSize` gives a dialog's footer buttons its least width and its height.
#[trial]
fn a_dialog_button_size_sizes_the_footer_buttons() {
    let mut fixture = Fixture::new(|ui| {
        let mut open = true;
        Dialog::new("Preferences")
            .opened(Bind::bound(&mut open))
            .buttons([FooterButton::new("Cancel", DialogRole::Cancel), FooterButton::new("OK", DialogRole::Accept)])
            .show(ui, |ui, _| {
                Text::new("General").show(ui);
            });
    });
    fixture.root_value(craft_ui::buttons::DialogButtonSize::new(82.0, 30.0));
    fixture.settle();
    let ok = fixture.by_label("OK").expect("the OK button").rect;
    assert!(ok.width() >= 82.0, "OK is at least 82 across: {ok:?}");
    assert!((ok.height() - 30.0).abs() < 0.5, "OK is 30 high: {ok:?}");
}

/// The content of the dialogs in their own windows below: wider than a dialog's least width, so the window's width is
/// the content's.
const WINDOW_CONTENT: Vec2 = Vec2::new(480.0, 120.0);

/// A frame of `windows` that shows an "Options" dialog in a window of its own from a flow with no room left, resizable
/// when `resizable`.
fn options_window_frame(windows: &craft_ui_test_kit::windows::Windows, resizable: bool) -> craft_ui_test_kit::windows::Out {
    options_window_frame_with(windows, resizable, vec![])
}

/// [`options_window_frame`] with `events` for the dialog's window.
fn options_window_frame_with(
    windows: &craft_ui_test_kit::windows::Windows,
    resizable: bool,
    events: Vec<egui::Event>,
) -> craft_ui_test_kit::windows::Out {
    windows.frame(vec![], events, |ui| {
        let full = Rect::from_min_size(ui.cursor().min, Vec2::ZERO);
        ui.scope_builder(egui::UiBuilder::new().max_rect(full), |ui| {
            let mut open = true;
            Dialog::new("Options")
                .resizable(resizable)
                .viewport()
                .opened(Bind::bound(&mut open))
                .buttons([FooterButton::new("Cancel", DialogRole::Cancel), FooterButton::new("OK", DialogRole::Accept)])
                .show(ui, |ui, _| {
                    ui.allocate_exact_size(WINDOW_CONTENT, egui::Sense::hover());
                });
        });
    })
}

/// The window facts of a child window at `rect`.
fn window_at(rect: Rect) -> egui::ViewportInfo {
    egui::ViewportInfo { inner_rect: Some(rect), outer_rect: Some(rect), native_pixels_per_point: Some(1.0), ..Default::default() }
}

/// Whether `size` holds the window content with a footer of one line of buttons and the padding around them, and is
/// about as wide as the content: no wider than a quarter again.
fn holds_the_content(size: Vec2) -> bool {
    size.x > WINDOW_CONTENT.x && size.y > WINDOW_CONTENT.y + 24.0 && size.x < WINDOW_CONTENT.x * 1.25
}

/// A wrapper that makes its own dialog follows the app's placement. The window with the answer also receives Escape.
#[trial]
fn dialog_placement_keeps_the_alert_and_its_keys_in_the_same_window() {
    use craft_host::target::{Caps, ShellInfo};
    use craft_ui::runtime::env::RootEnv;
    use craft_ui::testing::input::key_press;

    let mac = ShellInfo::default().os(Os::Mac).caps(Caps::native(Os::Mac));
    for shell in [ShellInfo::default(), mac] {
        let os = shell.os;
        for (prefer_window, embedded) in [(false, false), (true, false), (true, true)] {
            let windows = craft_ui_test_kit::windows::Windows::with(craft_ui::runtime::InstallSpec::new(
                shell.clone(),
                Arc::new(craft_ui::testing::windows::FakeSystem::new()),
            ));
            windows.ctx.set_embed_viewports(embedded);
            if prefer_window {
                let mut root = RootEnv::default();
                root.values.set(DialogPlacement::Viewport);
                windows.root_env(root);
            }

            let mut open = true;
            let mut frame = |root_keys, child_keys| {
                windows.frame(root_keys, child_keys, |ui| {
                    Alert::new("Missing preset", "Choose a different preset.").ok_label("Dismiss").opened(Bind::bound(&mut open)).show(ui);
                })
            };
            let mut out = frame(vec![], vec![]);
            for _ in 0..3 {
                out = frame(vec![], vec![]);
            }
            let (owner, _) = out
                .trees
                .iter()
                .find(|(_, tree)| tree.with_role(Role::BUTTON).into_iter().any(|button| tree.name_of(button) == Some("Dismiss")))
                .expect("the alert has an accessible answer");
            let own_window = prefer_window && !embedded;
            assert_eq!(*owner != ViewportId::ROOT, own_window, "{os:?}, preference {prefer_window}, embedded {embedded}");

            windows.focus(*owner);
            let escape = vec![key_press(egui::Key::Escape, Modifiers::NONE)];
            if own_window {
                frame(vec![], escape);
            } else {
                frame(escape, vec![]);
            }
            assert!(!open, "Escape in the window showing the alert dismisses it on {os:?}");
        }
    }
}

/// A native host whose application prefers dialogs in separate windows.
fn dialog_windows() -> craft_ui_test_kit::windows::Windows {
    let windows = craft_ui_test_kit::windows::Windows::new();
    let mut root = craft_ui::runtime::env::RootEnv::default();
    root.values.set(DialogPlacement::Viewport);
    windows.root_env(root);
    windows
}

/// The window other than the root's that shows a dialog once `host` ran for a few frames.
fn dialog_window(windows: &craft_ui_test_kit::windows::Windows, host: &mut DialogHost) -> Option<ViewportId> {
    for _ in 0..4 {
        windows.frame(vec![], vec![], |ui| host.run(ui));
    }
    let out = windows.frame(vec![], vec![], |ui| host.run(ui));
    out.trees.iter().map(|(window, _)| *window).find(|window| *window != ViewportId::ROOT)
}

/// The scope that shows a dialog decides its placement, even when another scope measured it first.
#[trial]
fn measuring_a_dialog_does_not_choose_its_window() {
    use craft_ui::runtime::env::with_env;
    use craft_ui::runtime::windows::WindowSpec;

    #[derive(Clone, Copy, Debug)]
    enum Request {
        Inherit,
        Window,
        Tool,
    }
    for (request, before) in
        [(Request::Inherit, false), (Request::Window, true), (Request::Window, false), (Request::Tool, true), (Request::Tool, false)]
    {
        let windows = dialog_windows();
        let mut owner = None;
        let out = windows.frame(vec![], vec![], |ui| {
            let choose = |dialog: Dialog<'static>| match request {
                Request::Inherit => dialog,
                Request::Window => dialog.viewport(),
                Request::Tool => dialog.viewport_with(WindowSpec::tool().takes_focus(false)),
            };
            let mut dialog = Dialog::new("Inspector").modeless();
            if before {
                dialog = choose(dialog);
            }
            dialog.measure_in(ui, craft_behavior::Proposal::Ideal, |ui, _| Text::new("Details").show(ui));
            if !before {
                dialog = choose(dialog);
            }
            with_env(
                ui,
                |scope| {
                    scope.values.set(DialogPlacement::Layer);
                },
                |ui| {
                    dialog.show(ui, |ui, _| {
                        Text::new("Details").show(ui);
                        owner = Some(WindowHost::of(ui.ctx()).current());
                    });
                },
            );
        });
        let owner = owner.expect("the dialog showed its contents");
        assert_eq!(owner == ViewportId::ROOT, matches!(request, Request::Inherit), "{request:?}, requested before measure: {before}");
        if matches!(request, Request::Tool) {
            let (_, builder) = out.builders.iter().find(|(id, _)| *id == owner).expect("the tool opened");
            assert_eq!(builder.active, Some(false), "the tool retained its focus policy, requested before measure: {before}");
        }
    }
}

/// A tool explicitly opened without focus should not take focus under the app's window preference.
#[trial]
fn dialog_placement_preserves_an_explicit_window_spec() {
    use craft_ui::runtime::windows::WindowSpec;

    let windows = dialog_windows();
    let out = windows.frame(vec![], vec![], |ui| {
        Dialog::new("Inspector").modeless().viewport_with(WindowSpec::tool().takes_focus(false)).show(ui, |ui, _| {
            Text::new("Details").show(ui);
        });
    });
    let (_, builder) = out.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("Inspector")).expect("the tool opened");
    assert_eq!(builder.active, Some(false), "the tool opened without taking focus");
}

/// A builder adding an explicit spec to a prepared dialog controls the final window.
#[trial]
fn dialog_placement_uses_the_last_explicit_window_spec() {
    use craft_ui::runtime::windows::WindowSpec;

    for existing_spec in [false, true] {
        let windows = craft_ui_test_kit::windows::Windows::new();
        let out = windows.frame(vec![], vec![], |ui| {
            let tool = Dialog::new("Inspector").modeless();
            let tool = if existing_spec { tool.viewport_with(WindowSpec::tool().takes_focus(true)) } else { tool.viewport() };
            tool.viewport_with(WindowSpec::tool().takes_focus(false)).viewport().show(ui, |ui, _| {
                Text::new("Details").show(ui);
            });
        });
        let (_, builder) = out.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("Inspector")).expect("the tool opened");
        assert_eq!(builder.active, Some(false), "the last explicit spec controls focus, existing spec: {existing_spec}");
    }
}

#[trial]
fn dialog_placement_keeps_a_refused_full_window_on_the_opener() {
    use craft_ui::contract::Overlay;

    let frame = |windows: &craft_ui_test_kit::windows::Windows| {
        windows.frame(vec![], vec![], |ui| {
            Dialog::new("Details").overlay(|layer| Overlay::full_window(layer.focus)).show(ui, |ui, _| {
                Text::new("Document settings").show(ui);
            });
        })
    };
    let first = frame(&dialog_windows());
    let child = first.builders.iter().find(|(_, spec)| spec.title.as_deref() == Some("Details")).expect("the window opens").0;
    let windows = dialog_windows();
    windows.refuse(child);
    for _ in 0..5 {
        frame(&windows);
    }
    let out = frame(&windows);
    assert_eq!(windows.refused_attempts(child), 1, "the full-window fallback lasts until the user closes it");
    assert!(out.texts.iter().any(|(id, texts)| {
        *id == ViewportId::ROOT && texts.iter().any(|painted| painted.text == "Document settings" && painted.visible_bounds.is_positive())
    }));
}

/// An externally controlled dialog can close and reopen before the frame retires unused fallbacks.
#[trial]
fn reopening_a_bound_dialog_retries_its_refused_window_in_the_same_frame() {
    let show = |ui: &mut Ui, mut open: bool| {
        Dialog::new("Details").opened(Bind::bound(&mut open)).show(ui, |ui, _| {
            Text::new("Document settings").show(ui);
        });
    };
    let first = dialog_windows().frame(vec![], vec![], |ui| show(ui, true));
    let child = first.builders.iter().find(|(_, spec)| spec.title.as_deref() == Some("Details")).expect("the window opens").0;
    let windows = dialog_windows();
    windows.refuse(child);
    for _ in 0..4 {
        windows.frame(vec![], vec![], |ui| show(ui, true));
    }
    assert_eq!(windows.refused_attempts(child), 1);
    windows.ctx.options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN.saturating_add(2));
    let mut passes = 0;
    windows.frame(vec![], vec![], |ui| {
        let pass = ui.ctx().current_pass_index();
        passes += 1;
        show(ui, pass != 1);
        if pass < 2 {
            ui.ctx().request_discard("close and reopen the bound dialog in separate passes");
        }
    });
    assert_eq!(passes, 3, "the frame shows, closes and reopens the dialog");
    assert_eq!(windows.refused_attempts(child), 2, "reopening through the binding starts a new native attempt");
}

/// A host can retire an opening directly, without running its dialog's close path.
#[trial]
fn a_replaced_dialog_retries_its_refused_window_after_host_cancellation() {
    let alert = || HostedAlert::new(Alert::new("Not saved", "Choose a different path."));
    let setup = || {
        let windows = dialog_windows();
        let mut host = DialogHost::new();
        host.open(alert());
        (windows, host)
    };
    let (windows, mut host) = setup();
    let out = windows.frame(vec![], vec![], |ui| host.run(ui));
    let child = out.builders.iter().find(|(_, spec)| spec.title.as_deref() == Some("Not saved")).expect("the alert opened").0;
    for before_layer in [false, true] {
        let (windows, mut host) = setup();
        windows.refuse(child);
        if before_layer {
            windows.ctx.options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
        }
        let frames = if before_layer { 1 } else { 4 };
        for _ in 0..frames {
            windows.frame(vec![], vec![], |ui| host.run(ui));
        }
        assert_eq!(windows.refused_attempts(child), 1);
        let mut replace = true;
        windows.frame(vec![], vec![], |ui| {
            if std::mem::take(&mut replace) {
                assert!(host.cancel::<HostedAlert>(ui.ctx()));
                host.take::<HostedAlert>();
                host.open(alert());
            }
            host.run(ui);
        });
        assert_eq!(windows.refused_attempts(child), 2, "the replacement starts a fresh opening, before_layer: {before_layer}");
    }
}

/// A child can replace an alert whose turn in the current host run is still pending. Retiring
/// the previous alert on the next pass must leave the child's fallback intact.
#[trial]
fn a_replacement_alert_keeps_its_refused_window_on_the_opener() {
    let setup = || {
        let windows = dialog_windows();
        let child = HostedAlert::new(Alert::new("Not saved", "Choose a different path."));
        let mut host = DialogHost::new();
        host.open(Asker { ask: false, child: Some(ChildDialog::new(child)), finish: None });
        host.open(HostedAlert::new(Alert::new("Previous alert", "The file changed.")));
        (windows, host)
    };
    let (windows, mut host) = setup();
    let out = windows.frame(vec![], vec![], |ui| host.run(ui));
    let child = out.builders.iter().find(|(_, spec)| spec.title.as_deref() == Some("Not saved")).expect("the replacement alert opened").0;

    let (windows, mut host) = setup();
    windows.refuse(child);
    for _ in 0..4 {
        windows.frame(vec![], vec![], |ui| host.run(ui));
    }

    assert_eq!(host.take::<HostedAlert>(), Some(DialogResult::Cancel), "the original alert was replaced");
    assert!(host.is_open::<HostedAlert>(), "the replacement still needs an answer");
    assert_eq!(windows.refused_attempts(child), 1, "the replacement stays on its fallback after its first refusal");
}

/// A dialog sized by its content opens at that size in a window of its own and keeps it, also when it is shown from a
/// flow with no room left. Measured in that flow, its footer buttons stacked and the window lost the difference to
/// the footer it showed in every frame; the window was also as wide as the room it was first given.
#[trial]
fn a_content_sized_dialog_in_its_own_window_keeps_its_size() {
    let windows = craft_ui_test_kit::windows::Windows::new();
    windows.child_info(window_at(Rect::from_min_size(Pos2::new(100.0, 100.0), vec2(900.0, 700.0))));
    let first = options_window_frame(&windows, false);
    let (window, builder) =
        first.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("Options")).expect("the dialog opened a window");
    let (window, opening) = (*window, builder.inner_size);
    let size = || windows.facts(window).inner_rect.expect("the window has a place").size();
    for _ in 0..6 {
        options_window_frame(&windows, false);
    }
    let settled = size();
    assert!(holds_the_content(settled), "the window holds the content and the footer: {settled:?}");
    assert!(opening.is_some_and(|opening| (settled - opening).abs().max_elem() < 0.5), "the window opens at that size: {opening:?}, {settled:?}");
    for _ in 0..6 {
        options_window_frame(&windows, false);
    }
    assert_eq!(size(), settled, "the window keeps its size from frame to frame");
}

/// A dialog in a window of its own that is not resizable is fixed at its content's size: the least and the largest
/// size the window is sent are that size, from the frame it opens on. With the overlay's limits, the window system
/// offered resizing and maximizing, and an open window was sent an unbounded largest size.
#[trial]
fn a_dialog_window_that_is_not_resizable_is_fixed_at_its_content_size() {
    let windows = craft_ui_test_kit::windows::Windows::new();
    windows.child_info(window_at(Rect::from_min_size(Pos2::new(100.0, 100.0), vec2(900.0, 700.0))));
    let first = options_window_frame(&windows, false);
    let (window, builder) =
        first.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("Options")).expect("the dialog opened a window");
    let window = *window;
    let opening = builder.inner_size.expect("the window opens at a size");
    assert_eq!(builder.resizable, Some(false), "the user does not resize the window");
    assert_eq!((builder.min_inner_size, builder.max_inner_size), (Some(opening), Some(opening)), "the window is fixed at its size");
    assert_eq!(builder.maximize_button, Some(false), "the window offers no maximize");
    for _ in 0..12 {
        let out = options_window_frame(&windows, false);
        for (_, command) in out.commands.iter().filter(|(id, _)| *id == window) {
            if let egui::ViewportCommand::MinInnerSize(size) | egui::ViewportCommand::MaxInnerSize(size) = command {
                assert_eq!(*size, opening, "the window stays fixed at its size: {command:?}");
            }
        }
    }
}

/// On Linux with no frame decision installed, a dialog in a window of its own shows one title row, its own: the window
/// has no system decorations, a drag beside the dialog's title moves the window, and a drag of its right edge resizes
/// the window only when the dialog is resizable.
#[trial]
fn a_dialog_window_on_linux_has_one_title_row_that_moves_it_and_edges_only_when_resizable() {
    for resizable in [true, false] {
        // The rule is Linux's: the shell runs on Linux whatever the OS the trial runs on.
        let shell = craft_host::target::ShellInfo::default().os(Os::Linux).caps(craft_host::target::Caps::native(Os::Linux));
        let windows = craft_ui_test_kit::windows::Windows::with(craft_ui::runtime::InstallSpec::new(
            shell,
            Arc::new(craft_ui::testing::windows::FakeSystem::new()),
        ));
        windows.child_info(window_at(Rect::from_min_size(Pos2::new(100.0, 100.0), vec2(900.0, 700.0))));
        let first = options_window_frame(&windows, resizable);
        let (window, builder) =
            first.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("Options")).expect("the dialog opened a window");
        let window = *window;
        assert_eq!(builder.decorations, Some(false), "resizable {resizable}: the window has no system title bar");
        let size = builder.inner_size.expect("the window opens at a size");
        windows.child_info(window_at(Rect::from_min_size(Pos2::new(100.0, 100.0), size)));
        let mut title = None;
        for _ in 0..4 {
            let out = options_window_frame(&windows, resizable);
            title = out
                .texts
                .iter()
                .find(|(id, _)| *id == window)
                .and_then(|(_, texts)| texts.iter().find(|text| text.text == "Options"))
                .map(|text| text.visible_bounds);
        }
        let title = title.expect("the dialog painted its title");
        let drag = |at: Pos2, by: Vec2| {
            let mut steps = vec![vec![pointer::moved(at)], vec![pointer::press(at)]];
            steps.extend((1..=4).map(|step| vec![pointer::moved(at + by * (step as f32 / 4.0))]));
            steps.push(vec![pointer::release(at + by)]);
            steps.push(vec![]);
            steps
                .into_iter()
                .flat_map(|events| options_window_frame_with(&windows, resizable, events).commands)
                .filter(|(id, _)| *id == window)
                .map(|(_, command)| command)
                .collect::<Vec<_>>()
        };
        let sent = drag(Pos2::new(title.max.x + 16.0, title.center().y), vec2(40.0, 20.0));
        assert!(sent.contains(&egui::ViewportCommand::StartDrag), "resizable {resizable}: a drag beside the title moves the window: {sent:?}");
        let sent = drag(Pos2::new(size.x - 1.0, size.y / 2.0), vec2(30.0, 0.0));
        let resized = sent.iter().any(|command| matches!(command, egui::ViewportCommand::BeginResize(_)));
        assert_eq!(resized, resizable, "resizable {resizable}: a drag of the right edge resizes the window: {sent:?}");
    }
}

/// A resizable dialog in a window of its own opens at its content's size, which is the least the window may be
/// resized to; the user enlarges it, the dialog fills it, and the window keeps the user's size.
#[trial]
fn a_resizable_dialog_in_its_own_window_opens_at_its_content_size_and_takes_the_users() {
    let windows = craft_ui_test_kit::windows::Windows::new();
    windows.child_info(window_at(Rect::from_min_size(Pos2::new(100.0, 100.0), vec2(900.0, 700.0))));
    let first = options_window_frame(&windows, true);
    let (window, builder) =
        first.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("Options")).expect("the dialog opened a window");
    let window = *window;
    let opening = builder.inner_size.expect("the window opens at a size");
    assert!(holds_the_content(opening), "the window opens at the content's size: {opening:?}");
    assert_eq!(builder.resizable, Some(true), "the user resizes the window");
    let least = builder.min_inner_size.expect("the window has a least size");
    assert!(least.x >= opening.x - 0.5 && least.y >= opening.y - 0.5, "the window is never smaller than its content: {least:?}, {opening:?}");
    // The OS opened the window at the size the builder asked for.
    let natural = Rect::from_min_size(Pos2::new(100.0, 100.0), opening);
    windows.child_info(window_at(natural));
    let ok_bottom = |out: &craft_ui_test_kit::windows::Out| {
        let (_, texts) = out.texts.iter().find(|(id, _)| *id == window).expect("the window painted");
        texts.iter().find(|text| text.text == "OK").expect("the OK button is painted").visible_bounds.max.y
    };
    let resized = |out: &craft_ui_test_kit::windows::Out| {
        out.commands.iter().any(|(id, command)| *id == window && matches!(command, egui::ViewportCommand::InnerSize(_)))
    };
    let mut at_natural = options_window_frame(&windows, true);
    for _ in 0..6 {
        at_natural = options_window_frame(&windows, true);
        assert!(!resized(&at_natural), "the window keeps the size it opened at");
    }
    // The user enlarges the window.
    let grown = Rect::from_min_size(natural.min, opening + vec2(200.0, 150.0));
    windows.child_info(window_at(grown));
    let mut at_grown = options_window_frame(&windows, true);
    for _ in 0..6 {
        at_grown = options_window_frame(&windows, true);
        assert!(!resized(&at_grown), "the window keeps the user's size");
    }
    assert_eq!(windows.facts(window).inner_rect, Some(grown), "the window keeps the user's size");
    assert!(ok_bottom(&at_grown) > ok_bottom(&at_natural) + 100.0, "the dialog fills the larger window, its footer at its foot");
}

/// A dialog opened at the start of a pass, as a command fired by a key or a menu opens it, holds the window from that
/// pass on, before its first show: an access click, a click released in that pass and a shortcut reach nothing behind
/// it (production TextureCraft ac7ffdbd). Each is checked against the same input with no dialog opening.
#[trial]
fn a_dialog_opened_by_a_command_holds_the_window_from_the_pass_it_opens_in() {
    use craft_ui::buttons::Button;
    use craft_ui::testing::focus::AccessActionKind;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let (open, clicks) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0_usize)));
    let (shown, opening, counted) = (Rc::clone(&host), Rc::clone(&open), Rc::clone(&clicks));
    let mut name = String::new();
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        if opening.take() {
            let _ = host.open_in(ui.ctx(), HostedAlert::new(Alert::new("Could not open", "The file is damaged.")));
        }
        TextField::new("Name", Bind::bound(&mut name)).show(ui);
        if craft_ui::contract::clicked(&Button::new("Add layer").show(ui)) {
            counted.set(counted.get() + 1);
        }
        host.run(ui);
    });
    fixture.settle();
    let add = fixture.by_label("Add layer").expect("the window's button shows");
    let close_alert = |fixture: &mut Fixture| {
        fixture.key(egui::Key::Escape, Modifiers::NONE).settle();
        assert!(host.borrow_mut().take::<HostedAlert>().is_some(), "the alert opened and Escape answered it");
    };

    fixture.access(AccessActionKind::Click, &add).settle();
    assert_eq!(clicks.get(), 1, "with no dialog an access click reaches the button");
    open.set(true);
    fixture.access(AccessActionKind::Click, &add).settle();
    assert_eq!(clicks.get(), 1, "an access click in the dialog's opening pass reaches nothing behind it");
    close_alert(&mut fixture);

    fixture.press(&add).release(&add).settle();
    assert_eq!(clicks.get(), 2, "with no dialog a click reaches the button");
    fixture.press(&add);
    open.set(true);
    fixture.release(&add).settle();
    assert_eq!(clicks.get(), 2, "a click released in the dialog's opening pass reaches nothing behind it");
    close_alert(&mut fixture);

    let field = fixture.by_label("Name").expect("the window's field shows");
    let undo_fired = |fixture: &mut Fixture| {
        take_output(fixture.ctx());
        fixture.key(egui::Key::Z, Modifiers::COMMAND).settle();
        take_output(fixture.ctx()).fired.iter().any(|fired| fired.command.id == EditCommands::Undo.id())
    };
    fixture.click(&field).settle();
    assert!(undo_fired(&mut fixture), "with no dialog the field's leftover Undo runs the window's Undo");
    fixture.click(&field).settle();
    open.set(true);
    let fired_in_opening = undo_fired(&mut fixture);
    assert!(!fired_in_opening, "a shortcut in the dialog's opening pass runs no command behind it");
    close_alert(&mut fixture);
}

/// Of two modal dialogs stacked on the host, only the top one takes Enter and Escape, and an access click on a button
/// of the covered one answers nothing (production TextureCraft a86da787).
#[trial]
fn only_the_top_of_two_stacked_dialogs_takes_the_keys_and_access_clicks() {
    use craft_ui::testing::focus::AccessActionKind;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = running(&host);
    host.borrow_mut().open(HostedUnsavedChangesDialog::new(UnsavedChangesDialog::new(CloseScope::Close, "poster.psd")));
    fixture.idle(6);
    let dont_save = reply(&fixture, |words| &words.unsaved_dont_save);
    for key in [egui::Key::Enter, egui::Key::Escape] {
        host.borrow_mut().open(HostedAlert::new(Alert::new("Could not open", "The file is damaged.")));
        fixture.idle(6);
        fixture.access(AccessActionKind::Click, &dont_save).idle(4);
        assert_eq!(unsaved_answer(&host), None, "{key:?}: an access click on the covered question answers nothing");
        fixture.key(key, Modifiers::NONE).idle(4);
        assert_eq!(host.borrow_mut().take::<HostedAlert>(), Some(DialogResult::Ok(())), "{key:?} answers the dialog on top");
        assert_eq!(unsaved_answer(&host), None, "{key:?} leaves the covered question unanswered");
        assert!(host.borrow().is_open::<HostedUnsavedChangesDialog>(), "{key:?}: the covered question stays open");
    }
    fixture.key(egui::Key::Escape, Modifiers::NONE).idle(4);
    assert_eq!(unsaved_answer(&host), Some(CloseAnswer::Cancel), "once uncovered, the question takes its own Escape");
}

/// A dialog with an Ask button that opens a question over itself, as a child.
struct Asking {
    child: Option<ChildDialog>,
}

impl StackDialog for Asking {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("asking")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        use craft_ui::buttons::Button;
        let mut ask = false;
        let shown = Dialog::new("Layer settings").id_salt("asking").show(ui, |ui, _| {
            ask = craft_ui::contract::clicked(&Button::new("Ask").show(ui));
        });
        if ask {
            self.child = Some(ChildDialog::new(HostedAlert::new(Alert::new("Layer locked", "Unlock it to edit it."))));
        }
        shown.output.closed.map(|_| DialogResult::Cancel)
    }

    fn take_child(&mut self) -> Option<ChildDialog> {
        self.child.take()
    }
}

/// Focus returns through nested dialogs: a question asked over a dialog, answered, gives the focus back to the control
/// in the dialog that asked, each time it is asked again; the dialog, closed, gives it back to the window's control
/// that opened it (production TextureCraft's modal dialog focus trials).
#[trial]
fn focus_returns_through_a_question_asked_over_a_dialog_to_the_window() {
    use craft_ui::buttons::Button;
    use craft_ui::testing::focus::AccessActionKind;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        if craft_ui::contract::clicked(&Button::new("Layer options").show(ui)) {
            let _ = host.open_unless_open(Asking { child: None });
        }
        host.run(ui);
    });
    fixture.settle();
    let opener = fixture.by_label("Layer options").expect("the opener shows");
    fixture.access(AccessActionKind::Focus, &opener).idle(2);
    fixture.key(egui::Key::Enter, Modifiers::NONE).settle();
    assert!(host.borrow().is_open::<Asking>(), "Enter on the opener opens the dialog");
    let ask = fixture.by_label("Ask").expect("the dialog's Ask shows");
    for round in 0..2 {
        fixture.access(AccessActionKind::Focus, &ask).idle(2);
        fixture.key(egui::Key::Enter, Modifiers::NONE).settle();
        assert!(host.borrow().is_open::<HostedAlert>(), "round {round}: Ask opens the question");
        assert_ne!(fixture.tree().focused_key(), ask.node, "round {round}: the question takes the focus");
        fixture.key(egui::Key::Enter, Modifiers::NONE).settle();
        assert!(host.borrow_mut().take::<HostedAlert>().is_some(), "round {round}: Enter answers the question");
        assert_eq!(fixture.tree().focused_key(), ask.node, "round {round}: the focus is back on Ask");
    }
    fixture.key(egui::Key::Escape, Modifiers::NONE).settle();
    assert!(!host.borrow().is_open::<Asking>(), "Escape closes the dialog");
    assert_eq!(fixture.tree().focused_key(), opener.node, "the focus is back on the window's opener");
}

/// Escape closes the topmost surface first: with a popover open from a button in a modeless dialog, an Escape at that
/// button closes the popover and leaves the dialog; the next Escape closes the dialog (production TextureCraft's
/// autosave recovery trials, the Properties popup case). The popover opts into its opener's Escape
/// (`Dismiss::opener_escape`), as a popover hung from a control inside another layer does.
#[trial]
fn escape_closes_a_popover_over_a_modeless_dialog_before_the_dialog() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::clicked;
    use craft_ui::contract::overlay::OpenerEscape;
    use craft_ui::testing::focus::AccessActionKind;
    let (open, popover) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(false)));
    let (shown, popped) = (Rc::clone(&open), Rc::clone(&popover));
    let mut fixture = Fixture::new(move |ui| {
        let mut now = shown.get();
        Dialog::new("Autosave copies").opened(Bind::bound(&mut now)).buttons([FooterButton::new(FOLDER_CANCEL, DialogRole::Cancel)]).modeless().show(
            ui,
            |ui, _| {
                let sort = Button::new("Sort").show(ui);
                let mut up = popped.get();
                if clicked(&sort) {
                    up = !up;
                }
                Popover::new("Sort order", Bind::bound(&mut up))
                    .opened_by(&sort)
                    .overlay(|mut overlay| {
                        overlay.dismiss = overlay.dismiss.opener_escape(OpenerEscape::Close);
                        overlay
                    })
                    .show(ui, |ui, _| {
                        Text::new("By date").show(ui);
                    });
                popped.set(up);
            },
        );
        shown.set(now);
    });
    fixture.settle();
    let sort = fixture.by_label("Sort").expect("the popover's opener shows");
    fixture.access(AccessActionKind::Focus, &sort).idle(2);
    fixture.key(egui::Key::Enter, Modifiers::NONE).idle(4);
    assert!(popover.get() && fixture.by_label("By date").is_some(), "Enter on the opener shows the popover");
    fixture.key(egui::Key::Escape, Modifiers::NONE).idle(4);
    assert!(!popover.get(), "the first Escape closes the popover");
    assert!(open.get(), "the first Escape leaves the dialog open");
    fixture.key(egui::Key::Escape, Modifiers::NONE).idle(4);
    assert!(!open.get(), "the next Escape closes the dialog");
}

/// In a window with a document canvas whose bare Tab hides the panels, Tab inside an open modal dialog moves the focus
/// between the dialog's controls and never hides the panels; with no dialog open the same Tab hides them (production
/// TextureCraft's tab_moves_focus_inside_the_dialog_without_hiding_the_panels).
#[trial]
fn a_bare_tab_never_hides_the_panels_while_a_modal_is_open() {
    use craft_ui::buttons::Button;
    use craft_ui::runtime::env::RootEnv;
    use craft_ui::runtime::focus::{KeyUse, host_canvas};
    use craft_ui::runtime::frame::ChromeToggle;
    let open = Rc::new(Cell::new(false));
    let shown = Rc::clone(&open);
    let canvas = egui::Id::unique("document canvas");
    let mut fixture = Fixture::new(move |ui| {
        ui.interact(ui.available_rect_before_wrap(), canvas, egui::Sense::click());
        host_canvas(ui.ctx(), canvas, KeyUse::CANVAS);
        let mut now = shown.get();
        Dialog::new("Bake settings").opened(Bind::bound(&mut now)).show(ui, |ui, _| {
            Button::new("Low").show(ui);
            Button::new("High").show(ui);
        });
        shown.set(now);
    });
    let mut root = RootEnv::default();
    root.tab_toggles_chrome = true;
    fixture.root(root);
    fixture.settle();
    let tab = |fixture: &mut Fixture| {
        take_output(fixture.ctx());
        fixture.key(egui::Key::Tab, Modifiers::NONE).idle(2);
        take_output(fixture.ctx()).chrome_toggles
    };
    assert_eq!(tab(&mut fixture), [(ViewportId::ROOT, ChromeToggle::Panels)], "with no dialog a bare Tab hides the panels");
    tab(&mut fixture);
    open.set(true);
    fixture.settle();
    let low = fixture.by_label("Low").expect("the dialog shows");
    fixture.access(craft_ui::testing::focus::AccessActionKind::Focus, &low).idle(2);
    assert!(tab(&mut fixture).is_empty(), "a bare Tab in the dialog hides no panel");
    assert!(open.get(), "the dialog stays open");
    let high = fixture.by_label("High").expect("the dialog's second button shows");
    assert_eq!(fixture.tree().focused_key(), high.node, "Tab moved the focus to the dialog's next control");
}

/// A dialog with an Ask button that asks the window to open a question (not a child of it), and finishes once told.
struct Parent {
    ask: Arc<AtomicBool>,
    close: Arc<AtomicBool>,
}

impl StackDialog for Parent {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("parent")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        use craft_ui::buttons::Button;
        let ask = Arc::clone(&self.ask);
        Dialog::new("Project settings").id_salt("parent").show(ui, |ui, _| {
            if craft_ui::contract::clicked(&Button::new("Ask").show(ui)) {
                ask.store(true, Ordering::Relaxed);
            }
        });
        self.close.swap(false, Ordering::Relaxed).then_some(DialogResult::Cancel)
    }
}

/// Focus return skips a parent dialog that closed while a question asked from it stayed open: answering the question
/// gives the focus to the window's control that opened the parent, not to a control of the closed dialog (production
/// TextureCraft's dialog_focus_skips_a_removed_parent_and_a_replacement_project, framework half).
#[trial]
fn focus_return_skips_a_parent_dialog_that_closed_under_its_question() {
    use craft_ui::buttons::Button;
    use craft_ui::testing::focus::AccessActionKind;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let (ask, close) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let (shown, asked, closing) = (Rc::clone(&host), Arc::clone(&ask), Arc::clone(&close));
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        if craft_ui::contract::clicked(&Button::new("Settings").show(ui)) {
            let _ = host.open_unless_open(Parent { ask: Arc::clone(&asked), close: Arc::clone(&closing) });
        }
        if asked.swap(false, Ordering::Relaxed) {
            let _ = host.open_in(ui.ctx(), HostedAlert::new(Alert::new("Project replaced", "The open project changed.")));
        }
        host.run(ui);
    });
    fixture.settle();
    let opener = fixture.by_label("Settings").expect("the opener shows");
    fixture.access(AccessActionKind::Focus, &opener).idle(2);
    fixture.key(egui::Key::Enter, Modifiers::NONE).settle();
    let ask_button = fixture.by_label("Ask").expect("the parent dialog shows");
    fixture.access(AccessActionKind::Focus, &ask_button).idle(2);
    fixture.key(egui::Key::Enter, Modifiers::NONE).settle();
    assert!(host.borrow().is_open::<HostedAlert>(), "Ask opens the question");
    close.store(true, Ordering::Relaxed);
    fixture.settle();
    assert!(!host.borrow().is_open::<Parent>(), "the parent dialog closed under the question");
    fixture.key(egui::Key::Enter, Modifiers::NONE).settle();
    assert!(host.borrow_mut().take::<HostedAlert>().is_some(), "Enter answers the question");
    assert_ne!(fixture.tree().focused_key(), ask_button.node, "the focus does not go back to the closed dialog's control");
    assert_eq!(fixture.tree().focused_key(), opener.node, "the focus goes back to the window's opener of the closed dialog");
}

/// A dialog that replaces an open one gives the focus back to the control that opened the first, whether the focus stood
/// in the replaced dialog or nowhere.
#[trial]
fn a_replacement_dialog_returns_the_focus_to_the_opener_of_the_first() {
    use craft_ui::testing::focus::AccessActionKind;

    fn parent(close: &Arc<AtomicBool>) -> Parent {
        Parent { ask: Arc::new(AtomicBool::new(false)), close: Arc::clone(close) }
    }

    for focused in [true, false] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let close = Arc::new(AtomicBool::new(false));
        let (shown, closing) = (Rc::clone(&host), Arc::clone(&close));
        let mut fixture = Fixture::new(move |ui| {
            let mut host = shown.borrow_mut();
            if craft_ui::contract::clicked(&Button::new("Settings").show(ui)) {
                host.open(parent(&closing));
            }
            host.run(ui);
        });
        fixture.settle();
        let opener = fixture.by_label("Settings").expect("the opener shows");
        fixture.access(AccessActionKind::Focus, &opener).idle(2);
        fixture.key(egui::Key::Enter, Modifiers::NONE).settle();
        let ask = fixture.by_label("Ask").expect("the first dialog shows");
        fixture.access(AccessActionKind::Focus, &ask).idle(2);
        if !focused {
            let held = fixture.focused().expect("the dialog's button has the focus");
            fixture.ctx().memory_mut(|memory| memory.surrender_focus(held));
            fixture.idle(2);
        }
        assert_eq!(fixture.focused().is_some(), focused, "precondition: the focus stands in the dialog or nowhere");
        host.borrow_mut().open(parent(&close));
        fixture.settle();
        assert!(host.borrow().is_open::<Parent>(), "focus in the first dialog {focused}: the replacement shows");
        close.store(true, Ordering::Relaxed);
        fixture.settle();
        assert!(!host.borrow().is_open::<Parent>(), "focus in the first dialog {focused}: the replacement closed");
        assert_eq!(fixture.tree().focused_key(), opener.node, "focus in the first dialog {focused}: the focus is back on its opener");
    }
}

/// A dialog opens with the focus on its default button, in the footer: the page keys scroll its body from there.
#[trial]
fn page_keys_on_a_footer_button_scroll_the_dialogs_body() {
    let mut fixture = Fixture::new(|ui| {
        Dialog::new("Long list").buttons([FooterButton::new("Done", DialogRole::Accept)]).show(ui, |ui, _| {
            for row in 0..80 {
                Text::new(format!("Row {row}")).show(ui);
            }
        });
    });
    fixture.window(vec2(500.0, 400.0)).settle();
    let done = fixture.by_label("Done").expect("the button shows").node;
    assert_eq!(fixture.tree().focused_key(), done, "the default button has the focus");
    let shown = |fixture: &Fixture| ["Row 0", "Row 79"].map(|row| fixture.by_label(row).is_some_and(|text| !fixture.tree().clipped(text.node)));
    let press = |fixture: &mut Fixture, key| {
        fixture.key(key, Modifiers::NONE).settle();
        shown(fixture)
    };
    assert_eq!(shown(&fixture), [true, false], "the dialog opens at its first row");
    assert_eq!(press(&mut fixture, egui::Key::PageDown), [false, false], "Page Down leaves the first row and does not reach the last");
    assert_eq!(press(&mut fixture, egui::Key::End), [false, true], "End shows the last row");
    assert_eq!(press(&mut fixture, egui::Key::Home), [true, false], "Home shows the first row");
    fixture.key(egui::Key::Tab, Modifiers::NONE).settle();
    assert_ne!(fixture.tree().focused_key(), done, "Tab moves on to the header's Close");
    assert_eq!(press(&mut fixture, egui::Key::PageDown), [false, false], "Page Down on the header's button scrolls the body too");
}

/// A dialog whose rows do not fit in its greatest height.
struct LongDialog;

impl StackDialog for LongDialog {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id("long-list")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        use craft_ui::contract::overlay::SizeLimits;

        let dialog = Dialog::new("Long list").overlay(|layer| layer.size_limits(SizeLimits::at_most(vec2(500.0, 300.0))));
        let buttons = [FooterButton::new("Cancel", DialogRole::Cancel), FooterButton::new("Done", DialogRole::Accept)];
        let shown = dialog.buttons(buttons).show(ui, |ui, _| {
            for row in 0..80 {
                Text::new(format!("Row {row}")).show(ui);
            }
        });
        shown.output.closed.map(|_| DialogResult::Cancel)
    }
}

/// A hosted dialog that replaces an open dialog starts with its body scrolled to the top.
#[trial]
fn a_replacement_dialog_starts_at_the_top_of_its_body() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = running(&host);
    host.borrow_mut().open(LongDialog);
    fixture.window(vec2(500.0, 400.0)).settle();
    let visible = |fixture: &Fixture, label: &str| fixture.by_label(label).is_some_and(|text| !fixture.tree().clipped(text.node));
    assert!(visible(&fixture, "Row 0"), "the first dialog starts at the top");
    fixture.key(egui::Key::End, Modifiers::NONE).settle();
    assert!(visible(&fixture, "Row 79") && !visible(&fixture, "Row 0"), "the first dialog is scrolled to the bottom");

    host.borrow_mut().open(LongDialog);
    fixture.settle();
    assert!(visible(&fixture, "Row 0") && !visible(&fixture, "Row 79"), "the replacement starts at the top");
}

/// A dialog in a window of its own starts at the top of its body each time it opens: one that replaces an open dialog, and
/// one opened again after it closed.
#[trial]
fn a_dialog_in_its_own_window_starts_at_the_top_each_time_it_opens() {
    use craft_ui::testing::input::key_press;

    for reopened in [false, true] {
        let windows = dialog_windows();
        windows.child_info(window_at(Rect::from_min_size(Pos2::new(100.0, 100.0), vec2(500.0, 300.0))));
        // Whether the dialog's window shows its first and its last row once `keys` had their effect.
        let rows = |host: &mut DialogHost, keys: Vec<egui::Event>| {
            let mut out = windows.frame(vec![], keys, |ui| host.run(ui));
            for _ in 0..30 {
                out = windows.frame(vec![], vec![], |ui| host.run(ui));
            }
            let painted: Vec<_> = out.texts.iter().filter(|(window, _)| *window != ViewportId::ROOT).flat_map(|(_, texts)| texts).collect();
            ["Row 0", "Row 79"].map(|row| painted.iter().any(|text| text.text == row && text.visible_bounds.is_positive()))
        };
        let mut host = DialogHost::new();
        host.open(LongDialog);
        let window = dialog_window(&windows, &mut host).expect("the dialog shows in its own window");
        windows.focus(window);
        assert_eq!(rows(&mut host, vec![]), [true, false], "reopened {reopened}: the first dialog starts at the top");
        let end = vec![key_press(egui::Key::End, Modifiers::NONE)];
        assert_eq!(rows(&mut host, end), [false, true], "reopened {reopened}: End scrolls it to the bottom");
        if reopened {
            assert!(host.cancel::<LongDialog>(&windows.ctx), "the open dialog cancels");
            assert_eq!(rows(&mut host, vec![]), [false, false], "the closed dialog is gone");
        }
        host.open(LongDialog);
        assert_eq!(rows(&mut host, vec![]), [true, false], "reopened {reopened}: the next dialog starts at the top");
    }
}

/// A dialog that replaces an open one in a window of its own takes its first focus there, as a newly opened one does.
#[trial]
fn a_replacement_dialog_in_its_own_window_takes_its_first_focus() {
    use craft_ui::testing::input::key_press;

    let windows = dialog_windows();
    let mut host = DialogHost::new();
    host.open(LongDialog);
    let window = dialog_window(&windows, &mut host).expect("the dialog shows in its own window");
    windows.focus(window);
    let focused = |host: &mut DialogHost, keys: Vec<egui::Event>| {
        windows.frame(vec![], keys, |ui| host.run(ui));
        for _ in 0..4 {
            windows.frame(vec![], vec![], |ui| host.run(ui));
        }
        let out = windows.frame(vec![], vec![], |ui| host.run(ui));
        let (_, tree) = out.trees.iter().find(|(shown, _)| *shown == window).expect("the dialog keeps its window");
        tree.name_of(tree.focused_key()).map(str::to_owned)
    };
    let first = focused(&mut host, vec![]);
    assert_eq!(first.as_deref(), Some("Done"), "a dialog opens on its default button");
    let moved = focused(&mut host, vec![key_press(egui::Key::Tab, Modifiers::NONE)]);
    assert!(moved.is_some() && moved != first, "Tab moves the focus to another button: {moved:?}");
    host.open(LongDialog);
    assert_eq!(focused(&mut host, vec![]), first, "the replacement opens on its default button too");
}

/// A hosted dialog that replaces an open one of its type opens anew, in a layer of the host's window and in a window of
/// its own: what its body resets as it opens is reset again, and only once while the dialog stays open.
#[trial]
fn a_replacement_dialog_opens_anew_in_a_layer_and_in_its_own_window() {
    use craft_ui::runtime::overlay;

    struct Watched(Arc<AtomicBool>);

    impl StackDialog for Watched {
        type Result = ();

        fn id(&self) -> DialogId {
            dialog_id("watched")
        }

        fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
            let opening = &self.0;
            let shown = Dialog::new("Watched").buttons([FooterButton::new("Done", DialogRole::Accept)]).show(ui, |ui, _| {
                if overlay::drawing_parent(ui.ctx()).is_some_and(|layer| overlay::opening(ui.ctx(), layer)) {
                    opening.store(true, Ordering::Relaxed);
                }
                Text::new("Row").show(ui);
            });
            shown.output.closed.map(|_| DialogResult::Cancel)
        }
    }

    for own_window in [false, true] {
        let windows = if own_window { dialog_windows() } else { craft_ui_test_kit::windows::Windows::new() };
        let opening = Arc::new(AtomicBool::new(false));
        let mut host = DialogHost::new();
        for turn in 1..=3 {
            host.open(Watched(Arc::clone(&opening)));
            for _ in 0..4 {
                windows.frame(vec![], vec![], |ui| host.run(ui));
            }
            assert!(opening.swap(false, Ordering::Relaxed), "dialog {turn} opens anew, in its own window: {own_window}");
            let out = windows.frame(vec![], vec![], |ui| host.run(ui));
            assert!(!opening.load(Ordering::Relaxed), "dialog {turn} stays open, in its own window: {own_window}");
            assert_eq!(out.trees.iter().any(|(window, _)| *window != ViewportId::ROOT), own_window, "dialog {turn}");
        }
    }
}

/// An explicit window spec keeps the dialog's natural opening and minimum size, even without a preceding viewport request.
#[trial]
fn an_explicit_window_spec_keeps_the_dialog_sized_to_its_content() {
    use craft_ui::runtime::windows::WindowSpec;

    for prepared in [true, false] {
        let windows = craft_ui_test_kit::windows::Windows::new();
        let first = windows.frame(vec![], vec![], |ui| {
            let dialog = Dialog::new("Options").resizable(true);
            let dialog = if prepared { dialog.viewport() } else { dialog };
            dialog.viewport_with(WindowSpec::dialog()).buttons([FooterButton::new("OK", DialogRole::Accept)]).show(ui, |ui, _| {
                ui.allocate_exact_size(WINDOW_CONTENT, egui::Sense::hover());
            });
        });
        let (_, builder) = first.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("Options")).expect("the dialog opened");
        assert!(builder.inner_size.is_some_and(holds_the_content), "opening size with prior viewport request {prepared}: {:?}", builder.inner_size);
        assert!(builder.min_inner_size.is_some_and(holds_the_content), "the minimum size keeps the content and footer visible");
    }
}
