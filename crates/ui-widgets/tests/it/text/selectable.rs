//! Selection parts: read-only text the user focuses with a press to select and copy, which Tab passes over
//! (`SelectableText`, a notice's title and message, a toast's text, a metadata table's values).

use craft_theme::variant::Tone;
use craft_ui::buttons::Button;
use craft_ui::contract::Pointer as _;
use craft_ui::contract::{Bind, CollectionEvent, Common, Component, Cx, MeasureCx, Props as _, Role, Show as _};
use craft_ui::notices::{Notice, NoticeAction, ToastStack};
use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, FireSource, Scope};
use craft_ui::runtime::env::{RootEnv, WindowKey};
use craft_ui::runtime::focus::{KeyUse, host_canvas};
use craft_ui::runtime::frame::{ChromeToggle, take_output};
use craft_ui::runtime::toast;
use craft_ui::style::StyleCx;
use craft_ui::table::{MetadataGroup, MetadataRow, MetadataTable};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{SelectableText, TextField};
use egui::{Event, Id, Key, Modifiers, Rect, Sense, Vec2, ViewportId};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn stop(fixture: &Fixture) -> Option<Id> {
    fixture.focused_stop().map(|(id, _)| id)
}

/// Tab goes from the field before the text to the one after it; a press on the text focuses it, and Select All then
/// Copy puts the whole text on the clipboard. Cut copies it too, as a label's selection does: read-only text removes
/// nothing, and the Cut is the text's, not the app's.
#[trial]
fn tab_passes_over_read_only_text_and_a_press_selects_it_for_copy() {
    let ids = Rc::new([Cell::new(Id::NULL), Cell::new(Id::NULL), Cell::new(Id::NULL)]);
    let seen = ids.clone();
    let mut fixture = Fixture::new(move |ui| {
        seen[0].set(TextField::new("Before", Bind::given(String::new())).id_salt("before").show(ui).response.id);
        seen[1].set(SelectableText::new("Path", "/projects/poster.indd").show(ui).id);
        seen[2].set(TextField::new("After", Bind::given(String::new())).id_salt("after").show(ui).response.id);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some(ids[0].get()));
    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some(ids[2].get()), "Tab passes over the read-only text");

    let text = fixture.by_label("Path").expect("the text has a node");
    fixture.click(&text);
    assert_eq!(stop(&fixture), Some(ids[1].get()), "a press focuses the text");
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.frame(vec![Event::Copy]);
    assert_eq!(fixture.copied(), ["/projects/poster.indd"]);
    fixture.frame(vec![Event::Cut]);
    assert_eq!(fixture.copied(), ["/projects/poster.indd"], "Cut copies the selected text");
}

/// Where `text` was painted.
fn painted(fixture: &Fixture, text: &str) -> Rect {
    fixture.texts().iter().find(|painted| painted.text == text).unwrap_or_else(|| panic!("{text:?} is painted")).rect
}

#[trial]
fn wrapped_selectable_text_is_clipped_to_its_scroll_body() {
    use craft_ui::contract::{ContainerProps, Scroll, ShowContainer as _, Sizing};
    use craft_ui_test_kit::body::Slab;

    let text = (0..200).map(|line| format!("line {line}")).collect::<Vec<_>>().join("\n");
    let shown = text.clone();
    let view = Rc::new(Cell::new(Rect::NOTHING));
    let seen = view.clone();
    let mut fixture = Fixture::new(move |ui| {
        let props = ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical());
        Slab::new(props).show(ui, |ui, _| {
            if let Some(rect) = craft_ui::testing::layout::scroll_view(ui) {
                seen.set(rect);
            }
            SelectableText::new("Text", shown.as_str()).multiline().show(ui);
        });
    });
    fixture.settle();
    let view = view.get();
    let painted = fixture.texts().iter().find(|run| run.text == text).expect("selectable text painted");
    assert!(painted.rect.height() > view.height());
    assert!(painted.clip.bottom() <= view.bottom() + 0.5);
}

/// The text's `Response` reports a primary click where it went up, with the click's modifiers, and each click of a
/// double click; a drag that selects and a secondary click report none.
#[trial]
fn selectable_text_response_reports_its_clicks_and_modifiers() {
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let seen = clicks.clone();
    let mut fixture = Fixture::new(move |ui| {
        let response = SelectableText::new("Length", "234 pt").show(ui);
        if craft_ui::contract::clicked(&response) {
            seen.borrow_mut().push((SelectableText::click_mods(&response).expect("release modifiers"), response.interact_pointer_pos_or_nan));
        }
    });
    fixture.settle();
    let at = painted(&fixture, "234 pt").center();
    fixture.click_at(at);
    assert_eq!(&*clicks.borrow(), &[(craft_keymap::Mods::NONE, at)]);
    clicks.borrow_mut().clear();
    fixture.advance(1.0);
    let button = |pressed, modifiers| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers };
    fixture.frame_through(vec![
        button(true, Modifiers::NONE),
        button(false, Modifiers::NONE),
        button(true, Modifiers::NONE),
        button(false, Modifiers::NONE),
    ]);
    assert_eq!(&*clicks.borrow(), &[(craft_keymap::Mods::NONE, at), (craft_keymap::Mods::NONE, at)]);
    clicks.borrow_mut().clear();
    fixture.advance(1.0);
    fixture.frame_through(vec![button(true, Modifiers::SHIFT), button(false, Modifiers::SHIFT), Event::ModifiersChanged(Modifiers::NONE)]);
    assert_eq!(&*clicks.borrow(), &[(craft_keymap::Mods { shift: true, ..craft_keymap::Mods::NONE }, at)]);
    clicks.borrow_mut().clear();
    let rect = painted(&fixture, "234 pt");
    fixture.drag_at(rect.left_center() + Vec2::new(1.0, 0.0), Vec2::new(rect.width() * 0.75, 0.0));
    assert!(clicks.borrow().is_empty(), "a drag that selects is no click");
    fixture.frame_through(vec![
        Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE },
        Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE },
    ]);
    assert!(clicks.borrow().is_empty(), "a secondary click is no click");
}

/// A bound command gets the text click and its release modifiers once. The response does not report a click.
#[trial]
fn selectable_text_dispatches_its_bound_command() {
    /// The app command bound to the text.
    const OPEN: &str = "trial.open_from_text";
    let clicked = Rc::new(Cell::new(false));
    let seen = clicked.clone();
    let mut fixture = Fixture::new(move |ui| {
        let response = SelectableText::new("Length", "234 pt").command(OPEN).show(ui);
        seen.set(seen.get() || craft_ui::contract::clicked(&response) || SelectableText::click_mods(&response).is_some());
    });
    let catalog = AppCatalog::new(vec![CommandDef::new(OPEN, "Open from Text", Scope::app())], 1).expect("catalog");
    fixture.commands(CommandInput::new().catalog(catalog)).settle();
    let at = painted(&fixture, "234 pt").center();
    fixture.frame_through(vec![Event::PointerMoved(at), primary(at, true, Modifiers::NONE)]);
    fixture.frame_through(vec![primary(at, false, Modifiers::SHIFT), Event::ModifiersChanged(Modifiers::NONE)]);

    let output = take_output(fixture.ctx());
    let fired: Vec<_> = output.fired.iter().filter(|fired| fired.command.id == OPEN).collect();
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].source, FireSource::Pointer);
    assert_eq!(fired[0].mods, craft_keymap::Mods { shift: true, ..craft_keymap::Mods::NONE });
    assert!(!clicked.get());
}

/// A press on the text held past egui's longest click and released where it went down is a click by the framework's
/// rule; the click is where the primary button went up, even when a secondary button goes up later in the same frame.
#[trial]
fn selectable_text_clicks_by_the_framework_press_rule() {
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let seen = clicks.clone();
    let pick = Rc::new(Cell::new(None));
    let seen_pick = pick.clone();
    let mut fixture = Fixture::new(move |ui| {
        let response = SelectableText::new("Length", "234 pt").show(ui);
        if craft_ui::contract::clicked(&response) {
            let pointer = craft_ui::runtime::pointer::frame(ui.ctx());
            seen_pick.set(Some((pointer.pick_pos, pointer.pick_mods)));
            seen.borrow_mut().push((SelectableText::click_mods(&response).expect("release modifiers"), response.interact_pointer_pos_or_nan));
        }
    });
    fixture.settle();
    let rect = painted(&fixture, "234 pt");
    let at = rect.center();
    let event = |button, pressed, pos, modifiers| Event::PointerButton { pos, button, pressed, modifiers };
    fixture.frame_through(vec![Event::PointerMoved(at)]);
    fixture.frame_through(vec![event(egui::PointerButton::Primary, true, at, Modifiers::NONE)]);
    fixture.advance(5.0);
    fixture.frame_through(Vec::new());
    fixture.frame_through(vec![event(egui::PointerButton::Primary, false, at, Modifiers::NONE)]);
    assert_eq!(&*clicks.borrow(), &[(craft_keymap::Mods::NONE, at)], "a long press is still a click");
    clicks.borrow_mut().clear();

    fixture.advance(1.0);
    let other = rect.left_center() + Vec2::new(1.0, 0.0);
    fixture.frame_through(vec![event(egui::PointerButton::Primary, true, at, Modifiers::NONE)]);
    fixture.frame_through(vec![event(egui::PointerButton::Secondary, true, at, Modifiers::NONE)]);
    pick.set(None);
    fixture.frame(vec![
        event(egui::PointerButton::Primary, false, at, Modifiers::NONE),
        Event::PointerMoved(other),
        event(egui::PointerButton::Secondary, false, other, Modifiers::SHIFT),
    ]);
    assert_eq!(&*clicks.borrow(), &[(craft_keymap::Mods::NONE, at)], "the click is the primary release's");
    assert_eq!(
        pick.get(),
        Some((Some(other), craft_keymap::Mods { shift: true, ..craft_keymap::Mods::NONE })),
        "the secondary release is the last release in the very pass that reported the primary click"
    );
}

/// A press that selects characters by moving within the slop, and a press the window's loss of focus cancels, report no
/// click.
#[trial]
fn selectable_text_reports_no_click_for_a_selecting_or_cancelled_press() {
    let clicks = Rc::new(Cell::new(0));
    let seen = clicks.clone();
    let mut fixture = Fixture::new(move |ui| {
        let response = SelectableText::new("Number", "2345").show(ui);
        if craft_ui::contract::clicked(&response) {
            seen.set(seen.get() + 1);
        }
    });
    fixture.settle();
    // egui's text selection starts its drag sooner than the framework's slop turns a press into one.
    fixture.ctx().options_mut(|options| options.input_options.max_click_dist = 0.5);
    let rect = painted(&fixture, "2345");
    let slop = craft_ui::runtime::pointer::frame(fixture.ctx()).slop;
    // The digits are equally wide: the middle of the second one lies a digit and a half in.
    let middle = rect.left_center() + Vec2::new(rect.width() * 1.5 / 4.0, 0.0);
    let (from, to) = (middle - Vec2::new(slop * 0.25, 0.0), middle + Vec2::new(slop * 0.25, 0.0));
    let event = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    fixture.frame_through(vec![Event::PointerMoved(from)]);
    fixture.frame_through(vec![event(from, true)]);
    fixture.frame_through(vec![Event::PointerMoved(to)]);
    fixture.frame_through(vec![event(to, false)]);
    assert_eq!(copy_all_selected(&mut fixture), ["3"], "the press selected a character");
    assert_eq!(clicks.get(), 0, "a press that selects is no click");

    fixture.advance(1.0);
    let at = rect.center();
    fixture.frame_through(vec![Event::PointerMoved(at)]);
    fixture.frame_through(vec![event(at, true)]);
    fixture.frame_through(vec![Event::WindowFocused(false)]);
    fixture.frame_through(vec![Event::WindowFocused(true), event(at, false)]);
    assert_eq!(clicks.get(), 0, "a cancelled press is no click");
}

/// Escape cancels a held text press without a click or command, and a later press still activates.
#[trial]
fn selectable_text_escape_cancels_a_held_press() {
    for bound in [false, true] {
        const OPEN: &str = "trial.open_after_escape";
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let mut fixture = Fixture::new(move |ui| {
            let text = SelectableText::new("Length", "234 pt");
            let response = if bound { text.command(OPEN).show(ui) } else { text.show(ui) };
            if craft_ui::contract::clicked(&response) {
                seen.set(seen.get() + 1);
            }
        });
        let catalog = AppCatalog::new(vec![CommandDef::new(OPEN, "Open after Escape", Scope::app())], 1).expect("catalog");
        fixture.commands(CommandInput::new().catalog(catalog)).settle();
        let at = painted(&fixture, "234 pt").center();
        fixture.frame_through(vec![Event::PointerMoved(at), primary(at, true, Modifiers::NONE)]);
        fixture.key(Key::Escape, Modifiers::NONE);
        fixture.frame_through(vec![primary(at, false, Modifiers::NONE)]);
        assert_eq!(clicks.get(), 0, "Escape cancels the held text press");
        assert!(take_output(fixture.ctx()).fired.is_empty(), "the canceled press fires no command");

        fixture.advance(1.0);
        fixture.click_at(at);
        assert_eq!(clicks.get(), usize::from(!bound), "a fresh press can activate");
        assert_eq!(take_output(fixture.ctx()).fired.len(), usize::from(bound));
    }
}

/// A released text press awaiting delivery is complete, so Escape does not cancel its click.
#[trial]
fn selectable_text_escape_preserves_a_deferred_release() {
    let clicks = Rc::new(Cell::new(0));
    let seen = clicks.clone();
    let mut fixture = Fixture::new(move |ui| {
        let response = SelectableText::new("Length", "234 pt").show(ui);
        if craft_ui::contract::clicked(&response) {
            seen.set(seen.get() + 1);
        }
    });
    fixture.settle();
    let at = painted(&fixture, "234 pt").center();
    fixture.frame_through(vec![Event::PointerMoved(at)]);
    fixture.frame(vec![primary(at, true, Modifiers::NONE)]);
    fixture.frame(vec![primary(at, false, Modifiers::NONE), primary(at, true, Modifiers::NONE), primary(at, false, Modifiers::NONE)]);
    fixture.frame(Vec::new());
    assert_eq!(craft_ui::runtime::pointer::frame(fixture.ctx()).release, Some(craft_behavior::PointerButton::Primary));
    assert_eq!(clicks.get(), 1, "the second release waits for its next pass");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.settle();
    assert_eq!(clicks.get(), 2, "the completed press still clicks");
}

/// A release deferred by the press machine belongs to the old child viewport when its pass counter restarts.
#[trial]
fn reopened_selectable_text_does_not_deliver_an_old_viewports_release() {
    let windows = craft_ui_test_kit::windows::Windows::new();
    let child = ViewportId::from_hash_of("selectable text viewport restart");
    let clicks = Cell::new(0);
    let center = Cell::new(egui::Pos2::ZERO);
    let pass = Cell::new(0);
    let show = |ui: &mut egui::Ui| {
        ui.ctx().show_viewport_immediate(child, egui::ViewportBuilder::default(), |ui, _| {
            pass.set(ui.ctx().cumulative_pass_nr());
            let response = SelectableText::new("Length", "234 pt").show(ui);
            center.set(response.rect.center());
            if craft_ui::contract::clicked(&response) {
                clicks.set(clicks.get() + 1);
            }
        });
    };
    let frame = |open, events| {
        windows.frame(vec![], events, |ui| {
            if open {
                show(ui);
            }
        });
    };
    let root_info = egui::ViewportInfo { focused: Some(false), ..Default::default() };
    windows.root_info(root_info.clone());
    windows.focus(child);
    frame(true, vec![]);
    frame(true, vec![]);
    let at = center.get();
    let down = || primary(at, true, Modifiers::NONE);
    let up = || primary(at, false, Modifiers::NONE);
    frame(true, vec![Event::PointerMoved(at)]);
    frame(true, vec![down()]);
    frame(true, vec![up(), down(), up()]);
    frame(true, vec![]);
    assert_eq!(clicks.get(), 1, "the second release waits for the next pass");
    let old_pass = pass.get();

    frame(false, vec![]);
    // The integration still lists the native window when egui recreates the omitted child. This exercises the
    // restart hook while retaining the viewport's runtime records through the root's closed-window prune.
    let mut input = egui::RawInput::default();
    input.viewports.insert(ViewportId::ROOT, root_info);
    input.viewports.insert(child, windows.facts(child));
    let _ = windows.ctx.run_ui(input, show);
    assert!(pass.get() <= old_pass, "the child's pass counter restarted");
    assert_eq!(clicks.get(), 1, "reopening cannot deliver a release from the old viewport");

    let at = center.get();
    frame(true, vec![Event::PointerMoved(at), primary(at, true, Modifiers::NONE)]);
    frame(true, vec![primary(at, false, Modifiers::NONE)]);
    frame(true, vec![]);
    assert_eq!(clicks.get(), 2, "a fresh press still clicks in the reopened viewport");
}

/// A press held when its window closes ends with it: in the window opened again, Escape with Ctrl held runs the command
/// bound to it instead of canceling that press. The chord is Ctrl+Alt+Escape, which the keymap reserves on no system;
/// it reserves Ctrl+Escape on Windows and binds no command to it there.
#[trial]
fn reopened_selectable_text_leaves_modified_escape_available() {
    use craft_host::target::Os;

    for os in [Os::Windows, Os::Mac, Os::Linux] {
        modified_escape_reaches_its_command(os);
    }
}

fn modified_escape_reaches_its_command(os: craft_host::target::Os) {
    use craft_ui::testing::input::key_press;

    const OPEN: &str = "trial.modified_escape";
    let windows = craft_ui_test_kit::windows::Windows::new();
    craft_ui::testing::windows::set_os(&windows.ctx, os);
    let child = ViewportId::from_hash_of("selectable text restart with a held press");
    let center = Cell::new(egui::Pos2::ZERO);
    let show = |ui: &mut egui::Ui| {
        ui.ctx().show_viewport_immediate(child, egui::ViewportBuilder::default(), |ui, _| {
            center.set(SelectableText::new("Length", "234 pt").show(ui).rect.center());
        });
    };
    let root = egui::ViewportInfo { focused: Some(false), ..Default::default() };
    windows.root_info(root.clone());
    windows.focus(child);
    let binding = Binding::parse("Ctrl+Alt+Escape").expect("modified Escape chord");
    let catalog = AppCatalog::new(vec![CommandDef::new(OPEN, "Modified Escape", Scope::app()).with_default(binding)], 1).expect("catalog");
    windows.commands(CommandInput::new().catalog(catalog));
    windows.frame(vec![], vec![], show);
    windows.frame(vec![], vec![], show);
    let at = center.get();
    windows.frame(vec![], vec![Event::PointerMoved(at)], show);
    windows.frame(vec![], vec![primary(at, true, Modifiers::NONE)], show);
    take_output(&windows.ctx);
    windows.frame(vec![], vec![], |_| {});

    // egui recreates the child while the integration still lists the native window.
    let mut input = egui::RawInput::default();
    input.viewports.insert(ViewportId::ROOT, root);
    input.viewports.insert(child, windows.facts(child));
    windows.send(child, vec![key_press(Key::Escape, Modifiers::CTRL | Modifiers::ALT)]);
    let _ = windows.ctx.run_ui(input, show);
    let fired = take_output(&windows.ctx).fired;
    assert_eq!(fired.iter().map(|fire| fire.command.id.as_str()).collect::<Vec<_>>(), [OPEN], "Ctrl+Alt+Escape runs its command on {os:?}");
}

#[derive(craft_ui::contract::Component)]
struct CancelTextPress {
    #[common]
    common: Common,
}

impl Component for CancelTextPress {
    const ROLE: Role = Role::GROUP;
    type Style = craft_ui_test_kit::contract::PlainStyle;
    type Output = egui::Response;

    fn style(_: &StyleCx<'_>, _: CancelTextPressStyleKey) -> Self::Style {
        Self::Style::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(8.0)
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        cx.cancel_press(craft_behavior::PressCancel::Host);
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

#[trial]
fn selectable_text_cancels_a_press_after_the_text_has_painted() {
    let cancel = Rc::new(Cell::new(false));
    let signal = cancel.clone();
    let clicks = Rc::new(Cell::new(0));
    let seen = clicks.clone();
    let mut fixture = Fixture::new(move |ui| {
        let response = SelectableText::new("Length", "234 pt").show(ui);
        if craft_ui::contract::clicked(&response) {
            seen.set(seen.get() + 1);
        }
        if signal.replace(false) {
            CancelTextPress { common: Common::new() }.show(ui);
        }
    });
    fixture.settle();
    let at = painted(&fixture, "234 pt").center();
    fixture.frame_through(vec![Event::PointerMoved(at), primary(at, true, Modifiers::NONE)]);
    cancel.set(true);
    fixture.frame(vec![]);
    fixture.frame_through(vec![primary(at, false, Modifiers::NONE)]);
    assert_eq!(clicks.get(), 0, "a host cancel after the text runs ends its captured press");
    fixture.click_at(at);
    assert_eq!(clicks.get(), 1, "the next press still clicks");
}

#[trial]
fn a_completed_text_click_survives_host_cancel_in_either_paint_order() {
    for cancel_first in [true, false] {
        let cancel = Rc::new(Cell::new(false));
        let clicks = Rc::new(Cell::new(0));
        let (signal, seen) = (cancel.clone(), clicks.clone());
        let mut fixture = Fixture::new(move |ui| {
            let cancel = signal.replace(false);
            if cancel && cancel_first {
                ui.push_id("cancel", |ui| CancelTextPress { common: Common::new() }.show(ui));
            }
            ui.push_id("text", |ui| {
                if craft_ui::contract::clicked(&SelectableText::new("Length", "234 pt").show(ui)) {
                    seen.set(seen.get() + 1);
                }
            });
            if cancel && !cancel_first {
                ui.push_id("cancel", |ui| CancelTextPress { common: Common::new() }.show(ui));
            }
        });
        fixture.settle();
        let at = painted(&fixture, "234 pt").center();
        fixture.frame(vec![Event::PointerMoved(at), primary(at, true, Modifiers::NONE)]);
        fixture.frame(vec![primary(at, false, Modifiers::NONE), primary(at, true, Modifiers::NONE), primary(at, false, Modifiers::NONE)]);
        fixture.frame(vec![]);
        assert_eq!(clicks.get(), 1, "the second release still awaits delivery");
        cancel.set(true);
        fixture.frame(vec![]);
        assert_eq!(clicks.get(), 2, "the completed click survives cancellation (cancel first: {cancel_first})");
    }
}

#[trial]
fn selectable_text_suppresses_a_deferred_shift_selection_release() {
    let clicks = Rc::new(Cell::new(0));
    let seen = clicks.clone();
    let mut fixture = Fixture::new(move |ui| {
        if craft_ui::contract::clicked(&SelectableText::new("Number", "2345").mono().show(ui)) {
            seen.set(seen.get() + 1);
        }
    });
    fixture.settle();
    let rect = painted(&fixture, "2345");
    let from = rect.left_center() + Vec2::new(1.0, 0.0);
    let to = rect.right_center() - Vec2::new(1.0, 0.0);
    fixture.frame(vec![Event::PointerMoved(from), primary(from, true, Modifiers::NONE)]);
    fixture.frame(vec![
        primary(from, false, Modifiers::NONE),
        Event::ModifiersChanged(Modifiers::SHIFT),
        Event::PointerMoved(to),
        primary(to, true, Modifiers::SHIFT),
        primary(to, false, Modifiers::SHIFT),
    ]);
    assert_eq!(clicks.get(), 1, "the first press clicks before the second release");
    fixture.frame(vec![]);
    assert_eq!(clicks.get(), 1, "the selection press owes delivery after its release");
    fixture.frame(vec![]);
    assert_eq!(clicks.get(), 1, "the deferred Shift release must not click");
    fixture.hold(Modifiers::NONE);
    assert_eq!(copy_all_selected(&mut fixture), ["2345"]);
}

#[trial]
fn selectable_text_suppresses_a_deferred_shift_collapse() {
    for bound in [false, true] {
        const OPEN: &str = "trial.open_after_selection";
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let mut fixture = Fixture::new(move |ui| {
            let text = SelectableText::new("Number", "2345").mono();
            let response = if bound { text.command(OPEN).show(ui) } else { text.show(ui) };
            if craft_ui::contract::clicked(&response) {
                seen.set(seen.get() + 1);
            }
        });
        let catalog = AppCatalog::new(vec![CommandDef::new(OPEN, "Open", Scope::app())], 1).expect("catalog");
        fixture.commands(CommandInput::new().catalog(catalog)).settle();
        let rect = painted(&fixture, "2345");
        let from = rect.left_center() + Vec2::new(1.0, 0.0);
        let to = rect.right_center() - Vec2::new(1.0, 0.0);
        fixture.click_at(from);
        fixture.advance(1.0);
        fixture.hold(Modifiers::SHIFT);
        fixture.click_at(to);
        assert_eq!(copy_all_selected(&mut fixture), ["2345"]);
        clicks.set(0);
        take_output(fixture.ctx());
        fixture.advance(1.0);

        fixture.frame(vec![Event::PointerMoved(to), primary(to, true, Modifiers::SHIFT)]);
        fixture.frame(vec![
            primary(to, false, Modifiers::SHIFT),
            Event::PointerMoved(from),
            primary(from, true, Modifiers::SHIFT),
            primary(from, false, Modifiers::SHIFT),
        ]);
        assert_eq!(clicks.replace(0), usize::from(!bound), "the unchanged Shift press clicks once");
        assert_eq!(take_output(fixture.ctx()).fired.len(), usize::from(bound));
        fixture.frame(vec![]);
        assert_eq!(clicks.get(), 0, "the collapse release is still deferred");
        assert!(take_output(fixture.ctx()).fired.is_empty());
        fixture.frame(vec![]);
        assert_eq!(clicks.get(), 0, "the deferred collapse does not click");
        assert!(take_output(fixture.ctx()).fired.is_empty(), "the deferred collapse does not fire the command");
        assert!(copy_all_selected(&mut fixture).is_empty(), "Shift collapsed the selection");
    }
}

/// A long press that crosses a character boundary within click slop selects a character without activating.
#[trial]
fn selectable_text_suppresses_a_long_press_that_extends_selection() {
    let clicked = Rc::new(Cell::new(false));
    let seen = clicked.clone();
    let mut fixture = Fixture::new(move |ui| {
        let response = SelectableText::new("Number", "2345").mono().show(ui);
        seen.set(seen.get() || craft_ui::contract::clicked(&response));
    });
    fixture.settle();
    let slop = craft_ui::runtime::pointer::frame(fixture.ctx()).slop;
    fixture.ctx().options_mut(|options| options.input_options.max_click_dist = slop);
    let rect = painted(&fixture, "2345");
    let middle = rect.left_center() + Vec2::new(rect.width() * 1.5 / 4.0, 0.0);
    let offset = Vec2::new(slop.min(rect.width() / 4.0) * 0.25, 0.0);
    let (from, to) = (middle - offset, middle + offset);
    fixture.frame_through(vec![Event::PointerMoved(from), primary(from, true, Modifiers::NONE)]);
    fixture.advance(5.0);
    fixture.frame_through(vec![Event::PointerMoved(to)]);
    fixture.frame_through(vec![primary(to, false, Modifiers::NONE)]);
    assert_eq!(copy_all_selected(&mut fixture), ["3"]);
    assert!(!clicked.get(), "the long press extended the selection");
}

/// Extending a double-click word selection within screen-space slop suppresses activation even after a long hold.
#[trial]
fn selectable_text_suppresses_extension_after_a_double_press() {
    for extend in [false, true] {
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let mut fixture = Fixture::new(move |ui| {
            let id = Id::unique("small-selectable");
            ui.ctx().set_transform_layer(egui::LayerId::new(egui::Order::Foreground, id), egui::emath::TSTransform::from_scaling(0.1));
            egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(egui::Pos2::new(10.0, 10.0)).show(ui.ctx(), |ui| {
                let response = SelectableText::new("Number", "2 3 4").mono().show(ui);
                if craft_ui::contract::clicked(&response) {
                    seen.set(seen.get() + 1);
                }
            });
        });
        fixture.settle();
        let rect = painted(&fixture, "2 3 4");
        let from = rect.left_center() + Vec2::new(rect.width() * 0.02, 0.0);
        let to = if extend { from + Vec2::new(rect.width() * 0.4, 0.0) } else { from };
        assert!(from.distance(to) < craft_ui::runtime::pointer::frame(fixture.ctx()).slop);
        fixture.click_at(from);
        assert_eq!(clicks.replace(0), 1);
        fixture.frame_through(vec![primary(from, true, Modifiers::NONE)]);
        fixture.advance(5.0);
        fixture.frame_through(vec![Event::PointerMoved(to)]);
        fixture.frame_through(vec![primary(to, false, Modifiers::NONE)]);
        assert_eq!(copy_all_selected(&mut fixture), [if extend { "2 3" } else { "2" }]);
        assert_eq!(clicks.get(), usize::from(!extend), "extended: {extend}");
    }
}

/// Shift selection must not activate, whether its release is immediate or deferred, including a bound command.
#[trial]
fn selectable_text_suppresses_shift_selection_on_press() {
    for bound in [false, true] {
        for immediate in [false, true] {
            const OPEN: &str = "trial.open_from_selection";
            let clicks = Rc::new(Cell::new(0));
            let seen = clicks.clone();
            let mut fixture = Fixture::new(move |ui| {
                let text = SelectableText::new("Number", "2345").mono();
                let response = if bound { text.command(OPEN).show(ui) } else { text.show(ui) };
                if craft_ui::contract::clicked(&response) {
                    seen.set(seen.get() + 1);
                }
            });
            let catalog = AppCatalog::new(vec![CommandDef::new(OPEN, "Open from Selection", Scope::app())], 1).expect("catalog");
            fixture.commands(CommandInput::new().catalog(catalog)).settle();
            let rect = painted(&fixture, "2345");
            let from = rect.left_center() + Vec2::new(1.0, 0.0);
            let to = rect.right_center() - Vec2::new(1.0, 0.0);
            fixture.click_at(from);
            clicks.set(0);
            take_output(fixture.ctx());
            fixture.advance(1.0);
            fixture.hold(Modifiers::SHIFT);
            fixture.click_at(from);
            assert_eq!(clicks.replace(0), usize::from(!bound), "an unchanged Shift caret still clicks");
            assert_eq!(take_output(fixture.ctx()).fired.len(), usize::from(bound));
            fixture.advance(1.0);
            let mut events = vec![Event::PointerMoved(to), primary(to, true, Modifiers::SHIFT)];
            if immediate {
                events.push(primary(to, false, Modifiers::SHIFT));
            }
            fixture.frame_through(events);
            if !immediate {
                fixture.frame_through(vec![primary(to, false, Modifiers::SHIFT)]);
            }
            fixture.hold(Modifiers::NONE);
            assert_eq!(copy_all_selected(&mut fixture), ["2345"]);
            assert_eq!(clicks.get(), 0, "Shift selection must not click");
            assert!(take_output(fixture.ctx()).fired.is_empty(), "Shift selection must not fire a command");

            // A Shift press can also change a nonempty selection into an empty one.
            fixture.advance(1.0);
            fixture.hold(Modifiers::SHIFT);
            let mut events = vec![Event::PointerMoved(from), primary(from, true, Modifiers::SHIFT)];
            if immediate {
                events.push(primary(from, false, Modifiers::SHIFT));
            }
            fixture.frame_through(events);
            if !immediate {
                fixture.frame_through(vec![primary(from, false, Modifiers::SHIFT)]);
            }
            assert!(copy_all_selected(&mut fixture).is_empty(), "Shift collapsed the selection");
            assert_eq!(clicks.get(), 0, "a changed Shift selection must not click even when empty");
            assert!(take_output(fixture.ctx()).fired.is_empty(), "collapsing with Shift must not fire a command");

            // Recreate the range for the ordinary collapse below.
            fixture.advance(1.0);
            fixture.click_at(to);
            fixture.hold(Modifiers::NONE);
            assert_eq!(copy_all_selected(&mut fixture), ["2345"]);
            assert_eq!(clicks.get(), 0);
            assert!(take_output(fixture.ctx()).fired.is_empty());

            // Collapsing the selection with an ordinary press still activates.
            fixture.advance(1.0);
            fixture.click_at(from);
            assert_eq!(clicks.get(), usize::from(!bound));
            assert_eq!(take_output(fixture.ctx()).fired.len(), usize::from(bound));
        }
    }
}

/// Repeated Shift presses extend the caret selection by words and lines without activating the component.
#[trial]
fn selectable_text_suppresses_shift_word_and_line_extension_on_press() {
    for bound in [false, true] {
        const OPEN: &str = "trial.open_from_extended_selection";
        let clicked = Rc::new(Cell::new(false));
        let seen = clicked.clone();
        let mut fixture = Fixture::new(move |ui| {
            let text = SelectableText::new("Number", "2345 6789").mono();
            let response = if bound { text.command(OPEN).show(ui) } else { text.show(ui) };
            seen.set(seen.get() || craft_ui::contract::clicked(&response));
        });
        let catalog = AppCatalog::new(vec![CommandDef::new(OPEN, "Open from Extended Selection", Scope::app())], 1).expect("catalog");
        fixture.commands(CommandInput::new().catalog(catalog)).settle();
        let rect = painted(&fixture, "2345 6789");
        let from = rect.left_center() + Vec2::new(1.0, 0.0);
        let to = rect.left_center() + Vec2::new(rect.width() * 2.0 / 9.0, 0.0);
        fixture.click_at(from);
        clicked.set(false);
        take_output(fixture.ctx());
        fixture.advance(1.0);
        fixture.hold(Modifiers::SHIFT);
        for expected in ["23", "2345", "2345 6789"] {
            fixture.click_at(to);
            assert_eq!(copy_all_selected(&mut fixture), [expected]);
            assert!(!clicked.get(), "extending the selection to {expected:?} must not click");
            assert!(take_output(fixture.ctx()).fired.is_empty(), "extending the selection must not fire a command");
        }
        // Repeating the line selection without changing it still activates.
        fixture.click_at(to);
        assert_eq!(copy_all_selected(&mut fixture), ["2345 6789"]);
        assert_eq!(clicked.get(), !bound);
        assert_eq!(take_output(fixture.ctx()).fired.len(), usize::from(bound));
    }
}

/// When the second press shares the first release's pass, the second click reports its own release modifiers.
#[trial]
fn selectable_text_deferred_click_keeps_release_modifiers() {
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let seen = clicks.clone();
    let mut fixture = Fixture::new(move |ui| {
        let response = SelectableText::new("Length", "234 pt").show(ui);
        if craft_ui::contract::clicked(&response) {
            let frame = craft_ui::runtime::pointer::frame(ui.ctx());
            seen.borrow_mut().push((SelectableText::click_mods(&response), frame.release, frame.mods));
        }
    });
    fixture.settle();
    let at = painted(&fixture, "234 pt").center();
    fixture.frame_through(vec![Event::PointerMoved(at)]);
    fixture.frame(vec![primary(at, true, Modifiers::NONE)]);
    fixture.frame_through(vec![
        primary(at, false, Modifiers::NONE),
        primary(at, true, Modifiers::NONE),
        primary(at, false, Modifiers::SHIFT),
        Event::ModifiersChanged(Modifiers::NONE),
    ]);
    let shift = craft_keymap::Mods { shift: true, ..craft_keymap::Mods::NONE };
    let none = craft_keymap::Mods::NONE;
    assert_eq!(&*clicks.borrow(), &[(Some(none), Some(craft_behavior::PointerButton::Primary), none), (Some(shift), None, none)]);
}

/// A widget that disappears for a pass cannot activate when it reappears under the release.
#[trial]
fn selectable_text_cancels_an_undrawn_press() {
    let visible = Rc::new(Cell::new(true));
    let show = visible.clone();
    let clicked = Rc::new(Cell::new(false));
    let seen = clicked.clone();
    let mut fixture = Fixture::new(move |ui| {
        if show.get() {
            let response = SelectableText::new("Length", "234 pt").show(ui);
            seen.set(seen.get() || craft_ui::contract::clicked(&response));
        }
    });
    fixture.settle();
    let at = painted(&fixture, "234 pt").center();
    fixture.frame_through(vec![Event::PointerMoved(at), primary(at, true, Modifiers::NONE)]);
    visible.set(false);
    fixture.frame(Vec::new());
    assert_eq!(fixture.passes(), 1);
    visible.set(true);
    fixture.frame_through(vec![primary(at, false, Modifiers::NONE)]);
    assert!(!clicked.get(), "the widget was absent while the button was down");
}

/// Activation requires an enabled, writable component throughout the press. Read-only text still selects and copies.
#[trial]
fn selectable_text_cancels_activation_when_disabled_or_read_only() {
    for unavailable in [(true, true), (false, false)] {
        let state = Rc::new(Cell::new((true, false)));
        let props = state.clone();
        let clicked = Rc::new(Cell::new(false));
        let seen = clicked.clone();
        let mut fixture = Fixture::new(move |ui| {
            let (enabled, read_only) = props.get();
            let response = SelectableText::new("Length", "234 pt").enabled(enabled).read_only(read_only).show(ui);
            seen.set(seen.get() || craft_ui::contract::clicked(&response));
        });
        fixture.settle();
        let at = painted(&fixture, "234 pt").center();
        fixture.frame_through(vec![Event::PointerMoved(at)]);
        state.set(unavailable);
        fixture.frame_through(vec![primary(at, true, Modifiers::NONE)]);
        state.set((true, false));
        fixture.frame_through(vec![primary(at, false, Modifiers::NONE)]);
        assert!(!clicked.get(), "the press began while activation was unavailable: {unavailable:?}");

        fixture.advance(1.0);
        fixture.frame_through(vec![primary(at, true, Modifiers::NONE)]);
        state.set(unavailable);
        fixture.frame_through(Vec::new());
        state.set((true, false));
        fixture.frame_through(vec![primary(at, false, Modifiers::NONE)]);
        assert!(!clicked.get(), "activation became unavailable during the press: {unavailable:?}");

        state.set(unavailable);
        fixture.advance(1.0);
        fixture.click_at(at);
        assert!(!clicked.get());
        if unavailable.0 {
            assert_eq!(copy_all(&mut fixture), ["234 pt"]);
        }
    }
}

/// A primary button event at `pos` with its own modifiers.
fn primary(pos: egui::Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers }
}

/// Copy in the focused text, without selecting first.
fn copy_all_selected(fixture: &mut Fixture) -> Vec<String> {
    fixture.frame(vec![Event::Copy]);
    fixture.copied().to_vec()
}

/// On a zoomed layer the click is reported in the layer's space, inside the text's own rect.
#[trial]
fn selectable_text_click_is_in_its_layer_space() {
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let shown = Rc::new(Cell::new(Rect::NOTHING));
    let (seen, placed) = (clicks.clone(), shown.clone());
    let mut fixture = Fixture::new(move |ui| {
        let id = Id::unique("zoomed-selectable");
        ui.ctx().set_transform_layer(egui::LayerId::new(egui::Order::Foreground, id), egui::emath::TSTransform::from_scaling(2.0));
        egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(egui::Pos2::new(10.0, 10.0)).show(ui.ctx(), |ui| {
            let response = SelectableText::new("Length", "234 pt").show(ui);
            placed.set(response.rect);
            if craft_ui::contract::clicked(&response) {
                seen.borrow_mut().push(response.interact_pointer_pos_or_nan);
            }
        });
    });
    fixture.settle();
    let rect = shown.get();
    fixture.click_at((rect.center().to_vec2() * 2.0).to_pos2());
    assert_eq!(&*clicks.borrow(), &[rect.center()], "the screen point is mapped into the layer, inside {rect:?}");
}

#[trial]
fn selectable_text_deferred_click_keeps_release_layer_space() {
    let scale = Rc::new(Cell::new(2.0));
    let zoom = scale.clone();
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let shown = Rc::new(Cell::new(Rect::NOTHING));
    let (seen, placed) = (clicks.clone(), shown.clone());
    let mut fixture = Fixture::new(move |ui| {
        let id = Id::unique("zoomed deferred selectable");
        ui.ctx().set_transform_layer(egui::LayerId::new(egui::Order::Foreground, id), egui::emath::TSTransform::from_scaling(zoom.get()));
        egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(egui::Pos2::new(10.0, 10.0)).show(ui.ctx(), |ui| {
            let response = SelectableText::new("Length", "234 pt").show(ui);
            placed.set(response.rect);
            if craft_ui::contract::clicked(&response) {
                seen.borrow_mut().push(response.interact_pointer_pos_or_nan);
            }
        });
    });
    fixture.settle();
    let at_layer = shown.get().center();
    let at = (at_layer.to_vec2() * scale.get()).to_pos2();
    fixture.frame(vec![Event::PointerMoved(at), primary(at, true, Modifiers::NONE)]);
    fixture.frame(vec![primary(at, false, Modifiers::NONE), primary(at, true, Modifiers::NONE), primary(at, false, Modifiers::NONE)]);
    fixture.frame(vec![]);
    assert_eq!(&*clicks.borrow(), &[at_layer], "the second release is still deferred");
    scale.set(4.0);
    fixture.frame(vec![]);
    assert_eq!(&*clicks.borrow(), &[at_layer, at_layer], "both releases happened at the original scale");
}

/// Read-only text, set on the text or inherited from its scope, reports no click and still selects and copies.
#[trial]
fn read_only_selectable_text_keeps_selection_without_reporting_activation() {
    for inherited in [false, true] {
        let clicked = Rc::new(Cell::new(false));
        let seen = clicked.clone();
        let mut fixture = Fixture::new(move |ui| {
            craft_ui::runtime::env::with_env(
                ui,
                |scope| scope.read_only = Some(inherited),
                |ui| {
                    let response = SelectableText::new("Length", "234 pt").read_only(!inherited).show(ui);
                    seen.set(seen.get() || craft_ui::contract::clicked(&response));
                },
            );
        });
        fixture.settle();
        fixture.click_at(painted(&fixture, "234 pt").center());
        assert!(!clicked.get(), "inherited read-only: {inherited}");
        assert_eq!(copy_all(&mut fixture), ["234 pt"]);
    }
}

/// Select All then Copy in the focused text.
fn copy_all(fixture: &mut Fixture) -> Vec<String> {
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.frame(vec![Event::Copy]);
    fixture.copied().to_vec()
}

/// A notice's title and message are two selection parts: Tab goes from the field before the notice to its action and
/// on to the field after it; a press on the message focuses it and Copy copies the message alone; a drag over the
/// start of the title selects part of it.
#[trial]
fn notice_title_and_message_select_and_copy_apart() {
    let ids = Rc::new([Cell::new(Id::NULL), Cell::new(Id::NULL), Cell::new(Id::NULL)]);
    let seen = ids.clone();
    let mut fixture = Fixture::new(move |ui| {
        seen[0].set(TextField::new("Before", Bind::given(String::new())).id_salt("before").show(ui).response.id);
        let notice = Notice::new(Tone::Warn, "The link to poster.png is broken.").title("Missing file").action(NoticeAction::new("Relink"));
        seen[1].set(notice.id_salt("notice").show(ui).response.id);
        seen[2].set(TextField::new("After", Bind::given(String::new())).id_salt("after").show(ui).response.id);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some(ids[1].get()), "Tab reaches the notice's action");
    assert!(fixture.focused_stop().is_some_and(|(_, part)| part.is_some()));
    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(stop(&fixture), Some(ids[2].get()), "Tab passes over the title and message");

    let message = painted(&fixture, "The link to poster.png is broken.");
    fixture.click_at(message.center());
    assert_eq!(stop(&fixture), Some(ids[1].get()), "a press focuses the message");
    assert_eq!(copy_all(&mut fixture), ["The link to poster.png is broken."]);

    let title = painted(&fixture, "Missing file");
    fixture.drag_at(title.left_center() + Vec2::new(1.0, 0.0), Vec2::new(title.width() / 2.0, 0.0));
    fixture.frame(vec![Event::Copy]);
    let copied = fixture.copied().last().cloned().unwrap_or_default();
    assert!(!copied.is_empty() && "Missing file".starts_with(&copied) && copied != "Missing file", "the drag selected {copied:?}");
}

/// A toast card's message is selectable: a press, Select All and Copy copy it and leave the card up, and Tab passes
/// over the text to the card's dismiss button.
#[trial]
fn toast_text_selects_and_copies() {
    let mut fixture = Fixture::new(|ui| {
        let ctx = ui.ctx().clone();
        let window = WindowKey::new("toast-text");
        if toast::cards(&ctx, &window).is_empty() {
            let card = toast::Toast::new("poster.png was saved to Pictures.").tone(Tone::Good).title("Exported").timeout(None);
            toast::post(&ctx, &window, card);
        }
        ToastStack::show(ui, &window, ui.max_rect());
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    let dismiss = fixture.focused_stop();
    fixture.key(Key::Tab, Modifiers::NONE);
    assert_eq!(fixture.focused_stop(), dismiss, "Tab stays on the dismiss button, the card's one Tab stop");
    assert!(dismiss.is_some_and(|(_, part)| part.is_some()), "Tab reaches the dismiss button");

    let message = painted(&fixture, "poster.png was saved to Pictures.");
    fixture.click_at(message.center());
    assert_eq!(copy_all(&mut fixture), ["poster.png was saved to Pictures."]);
    fixture.settle();
    assert!(fixture.texts().iter().any(|painted| painted.text == "Exported"), "the card stays up");
}

/// A metadata table's value is selectable: a press on it, Select All and Copy copy the value, the press selects no
/// row, and Tab passes over the values.
#[trial]
fn metadata_value_copies_without_selecting_the_row() {
    let selected = Rc::new(Cell::new(false));
    let seen = selected.clone();
    let groups = vec![MetadataGroup::new("Camera", vec![MetadataRow::new("Make", "FUJIFILM"), MetadataRow::new("Model", "X100V")])];
    let mut fixture = Fixture::new(move |ui| {
        let out = MetadataTable::new("Metadata", &groups).show(ui);
        if out.table.iter().flat_map(|table| &table.events).any(|event| matches!(event, CollectionEvent::Selection { .. })) {
            seen.set(true);
        }
    });
    fixture.settle();
    for _ in 0..3 {
        fixture.key(Key::Tab, Modifiers::NONE);
        assert!(fixture.focused_stop().is_none_or(|(_, part)| part.is_none()), "Tab passes over the values: {:?}", fixture.focused_stop());
    }

    let value = painted(&fixture, "X100V");
    fixture.click_at(value.center());
    assert_eq!(copy_all(&mut fixture), ["X100V"]);
    assert!(!selected.get(), "the press on the value selected no row");
}

/// In a window with a document canvas whose Tab toggles the panels, read-only text a press or a drag focused to select
/// from is no text field: Tab toggles the panels from it, as from the button a press focused, and leaves the focus on
/// it. Guards the press that focuses a selection part, which no framework shape wins (egui's text widget takes it), being
/// recorded as a press.
#[trial]
fn tab_toggles_the_panels_from_read_only_text_a_press_or_drag_focused() {
    let text = Rc::new(Cell::new(Id::NULL));
    let seen = text.clone();
    let canvas = Id::unique("document canvas");
    let mut fixture = Fixture::new(move |ui| {
        Button::new("Save").show(ui);
        seen.set(SelectableText::new("Path", "/projects/poster.indd").show(ui).id);
        ui.interact(ui.available_rect_before_wrap(), canvas, Sense::click());
        host_canvas(ui.ctx(), canvas, KeyUse::CANVAS);
    });
    let mut root = RootEnv::default();
    root.tab_toggles_chrome = true;
    fixture.root(root);
    fixture.settle();
    let tab = |fixture: &mut Fixture| {
        take_output(fixture.ctx());
        fixture.key(Key::Tab, Modifiers::NONE);
        take_output(fixture.ctx()).chrome_toggles
    };
    let path = painted(&fixture, "/projects/poster.indd");
    for dragged in [false, true] {
        let button = fixture.by_label("Save").expect("the button has a node");
        fixture.click(&button);
        assert_eq!(tab(&mut fixture), [(ViewportId::ROOT, ChromeToggle::Panels)], "the pressed button (dragged {dragged})");
        if dragged {
            fixture.drag_at(path.left_center() + Vec2::new(1.0, 0.0), Vec2::new(path.width() / 2.0, 0.0));
        } else {
            fixture.click_at(path.center());
        }
        assert_eq!(stop(&fixture), Some(text.get()), "the gesture focused the text (dragged {dragged})");
        assert_eq!(tab(&mut fixture), [(ViewportId::ROOT, ChromeToggle::Panels)], "the pressed text (dragged {dragged})");
        assert_eq!(stop(&fixture), Some(text.get()), "the toggle moved no focus (dragged {dragged})");
    }
}
