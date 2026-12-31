//! `Menu::tab_exits`: Tab in an anchored menu leaves it for the next stop after its opener and closes it without
//! running a row; without it, Tab stays in the menu.

use craft_ui::buttons::Button;
use craft_ui::choice::{Radio, RadioGroup};
use craft_ui::contract::{Bind, Overlay, Props as _, Role, Show as _, ShowContainer as _, Trigger};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::popover::Popover;
use craft_ui::runtime::focus::{self, FocusTarget, TabReach};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use craft_ui::value_drag::Slider;
use egui::{Id, Key, Modifiers};
use std::cell::Cell;
use std::rc::Rc;

/// "Before", a "Preset" button opening a menu of two presets, and "After"; the menu opened from the keyboard.
struct Rig {
    fixture: Fixture,
    ran: Rc<Cell<u32>>,
    before: Rc<Cell<Option<Id>>>,
    opener: Rc<Cell<Option<Id>>>,
    after: Rc<Cell<Option<Id>>>,
}

fn rig(exits: bool) -> Rig {
    rig_with_offer(exits, false)
}

fn rig_with_offer(exits: bool, offer: bool) -> Rig {
    let transient = Cell::new(None);
    let ran = Rc::new(Cell::new(0));
    let before = Rc::new(Cell::new(None));
    let after = Rc::new(Cell::new(None));
    let opener = Rc::new(Cell::new(None));
    let (shown_ran, shown_before, shown_after, shown_opener) = (ran.clone(), before.clone(), after.clone(), opener.clone());
    let mut fixture = Fixture::new(move |ui| {
        shown_before.set(Some(Button::new("Before").show(ui).id));
        let preset = Button::new("Preset").show(ui);
        shown_opener.set(Some(preset.id));
        let menu = Menu::new("Presets").opened_by(&preset, Trigger::Press);
        let menu = if exits { menu.tab_exits() } else { menu };
        menu.show(ui, |ui, _| {
            if MenuItem::new("Linear").show(ui).ran {
                shown_ran.set(shown_ran.get() + 1);
            }
            if MenuItem::new("Strong").show(ui).ran {
                shown_ran.set(shown_ran.get() + 1);
            }
        });
        if offer && !focus::focused_rec(ui.ctx()).is_some_and(|rec| Some(rec.stop.id) == transient.get()) {
            transient.set(Some(Button::new("Offer").show(ui).id));
        }
        shown_after.set(Some(Button::new("After").show(ui).id));
    });
    fixture.settle();
    focus::request(fixture.ctx(), FocusTarget::Id(opener.get().expect("the opener ran")));
    fixture.settle();
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert!(fixture.by_label("Linear").is_some(), "Enter on the focused opener opens the menu");
    Rig { fixture, ran, before, opener, after }
}

impl Rig {
    fn menu_open(&self) -> bool {
        !self.fixture.by_role(Role::MENU).is_empty()
    }

    fn tab(&mut self) {
        self.fixture.key(Key::Tab, Modifiers::NONE);
        self.fixture.settle();
    }

    fn focused(&self) -> Option<Id> {
        self.fixture.focused_stop().map(|(id, _)| id)
    }
}

#[trial]
fn tab_stays_in_a_menu_by_default() {
    let mut rig = rig(false);
    rig.tab();
    assert!(rig.menu_open(), "the menu stays open");
    assert_ne!(rig.fixture.focused_stop().map(|(id, _)| id), rig.after.get(), "the focus stays in the menu");
}

/// The outer menu lets Tab leave, but the default submenu keeps both traversal directions inside itself.
#[trial]
fn tab_stays_in_a_trapping_submenu_of_a_tab_exits_menu() {
    let nested_first = Rc::new(Cell::new(None));
    let nested_last = Rc::new(Cell::new(None));
    let (first, last) = (nested_first.clone(), nested_last.clone());
    let mut fixture = Fixture::new(move |ui| {
        Button::new("Before presets").show(ui);
        let opener = Button::new("Choose preset").show(ui);
        Menu::new("Presets").opened_by(&opener, Trigger::Click).tab_exits().show(ui, |ui, _| {
            Menu::submenu_row(ui, "Built-in presets", |ui, _| {
                first.set(Some(MenuItem::new("Soft preset").show(ui).response.id));
                last.set(Some(MenuItem::new("Strong preset").show(ui).response.id));
            });
        });
        Button::new("After presets").show(ui);
    });
    fixture.settle();
    let opener = fixture.by_label("Choose preset").expect("the outer menu's opener");
    fixture.click(&opener).settle();
    let row = fixture.by_label("Built-in presets").expect("the outer menu shows its submenu row");
    fixture.frame(vec![craft_ui::testing::pointer::moved(row.center())]).settle();
    assert!(fixture.by_label("Soft preset").is_some(), "the real submenu is open");
    let first = nested_first.get().expect("the first submenu stop was shown");
    let last = nested_last.get().expect("the last submenu stop was shown");
    for (start, modifiers) in [(last, Modifiers::NONE), (first, Modifiers::SHIFT)] {
        focus::request(fixture.ctx(), FocusTarget::Id(start));
        fixture.settle();
        assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(start), "traversal starts inside the submenu");
        fixture.key(Key::Tab, modifiers).settle();
        assert!(fixture.focused_stop().is_some_and(|(id, _)| id == first || id == last), "the inner trap keeps focus for {modifiers:?}");
        assert!(fixture.by_label("Soft preset").is_some(), "the submenu stays open for {modifiers:?}");
    }
}

/// A dialog mounted by an exiting menu owns traversal, even though its parent would let Tab leave.
/// Window rank keeps the parent popup open without changing the dialog focus trap.
#[trial]
fn tab_stays_in_a_dialog_opened_inside_a_tab_exits_menu() {
    let open = Rc::new(Cell::new(false));
    let first = Rc::new(Cell::new(None));
    let last = Rc::new(Cell::new(None));
    let (shown_open, shown_first, shown_last) = (open.clone(), first.clone(), last.clone());
    let mut fixture = Fixture::new(move |ui| {
        Button::new("Before options").show(ui);
        let opener = Button::new("Options").show(ui);
        Menu::new("Options menu").opened_by(&opener, Trigger::Click).tab_exits().show(ui, |ui, _| {
            MenuItem::new("Menu option").show(ui);
            let mut dialog_open = shown_open.get();
            Popover::new("Option details", Bind::bound(&mut dialog_open))
                .overlay(|_| Overlay::dialog().modeless())
                .initial_focus(focus::Initial::First)
                .show(ui, |ui, _| {
                    shown_first.set(Some(Button::new("First dialog control").show(ui).id));
                    shown_last.set(Some(Button::new("Last dialog control").show(ui).id));
                });
            shown_open.set(dialog_open);
        });
        Button::new("After options").show(ui);
    });
    fixture.settle();
    let opener = fixture.by_label("Options").expect("the menu's opener");
    fixture.click(&opener).settle();
    assert!(fixture.by_label("Menu option").is_some(), "the exiting menu is open before its dialog is mounted");
    open.set(true);
    fixture.settle();
    let first = first.get().expect("the dialog's first control");
    let last = last.get().expect("the dialog's last control");
    assert!(open.get() && fixture.by_label("First dialog control").is_some(), "the nested dialog is shown");
    assert!(fixture.by_label("Menu option").is_some(), "the parent menu remains open");
    assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(first), "traversal starts inside the dialog");
    for (end, modifiers) in [(last, Modifiers::SHIFT), (first, Modifiers::NONE)] {
        fixture.key(Key::Tab, modifiers).settle();
        assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(end), "Tab wraps inside the dialog for {modifiers:?}");
        assert!(open.get(), "the dialog stays open for {modifiers:?}");
    }
}

#[trial]
fn tab_leaves_a_tab_exits_menu_for_the_stop_after_its_opener() {
    let mut rig = rig(true);
    rig.tab();
    assert!(!rig.menu_open(), "the menu closes");
    assert_eq!(rig.ran.get(), 0, "no row runs");
    assert_eq!(rig.fixture.focused_stop().map(|(id, _)| id), rig.after.get(), "the focus moves to the stop after the opener");
}

#[trial]
fn tab_leaves_the_menu_and_continues_past_a_stop_gone_on_arrival() {
    let mut rig = rig_with_offer(true, true);
    assert!(rig.fixture.by_label("Offer").is_some(), "the transient stop is the next entry after the opener");
    rig.tab();
    assert!(!rig.menu_open(), "the menu closes even though the first Tab destination went away");
    assert_eq!(rig.ran.get(), 0, "no row runs");
    assert_eq!(rig.focused(), rig.after.get(), "focus advances to the next still-shown entry");
}

#[trial]
fn arrows_still_move_through_a_tab_exits_menu() {
    let mut rig = rig(true);
    rig.fixture.key(Key::ArrowDown, Modifiers::NONE);
    rig.fixture.settle();
    assert!(rig.menu_open(), "an arrow key keeps the menu open");
    rig.fixture.key(Key::Enter, Modifiers::NONE);
    rig.fixture.settle();
    assert_eq!(rig.ran.get(), 1, "Enter runs the row the arrows reached");
}

#[trial]
fn shift_tab_leaves_a_tab_exits_menu_for_the_stop_before_its_opener() {
    let mut rig = rig(true);
    rig.fixture.key(Key::ArrowDown, Modifiers::NONE);
    rig.fixture.key(Key::Tab, Modifiers::SHIFT);
    rig.fixture.settle();
    assert!(!rig.menu_open(), "the menu closes");
    assert_eq!(rig.ran.get(), 0, "no row runs");
    assert_eq!(rig.focused(), rig.before.get(), "the focus moves to the stop before the opener, not back to the opener");
}

/// An Escape closes the menu and gives the focus back to its opener; a Tab pressed while the menu still plays its exit
/// goes on to the stop after the opener, and the closing menu does not take the focus back.
#[trial]
fn tab_right_after_escape_goes_on_from_the_opener_of_a_tab_exits_menu() {
    let mut rig = rig(true);
    rig.fixture.key(Key::ArrowDown, Modifiers::NONE);
    rig.fixture.key(Key::Escape, Modifiers::NONE);
    assert_eq!(rig.focused(), rig.opener.get(), "Escape gives the focus back to the opener");
    rig.fixture.key(Key::Tab, Modifiers::NONE);
    rig.fixture.settle();
    assert!(!rig.menu_open(), "the menu is closed");
    assert_eq!(rig.ran.get(), 0, "no row runs");
    assert_eq!(rig.focused(), rig.after.get(), "the focus goes on to the stop after the opener and stays there");
}

/// Where Tab reaches only text fields (a Mac's default), a `tab_exits` menu's non-text opener is no Tab entry itself: it
/// still holds its place in the order, so Tab goes on to the field after it and Shift+Tab to the one before.
#[trial]
fn tab_that_reaches_only_fields_leaves_a_tab_exits_menu_for_the_field_beside_its_opener() {
    let before = Rc::new(Cell::new(None));
    let after = Rc::new(Cell::new(None));
    let opener = Rc::new(Cell::new(None));
    let (shown_before, shown_after, shown_opener) = (before.clone(), after.clone(), opener.clone());
    let mut text = (String::new(), String::new());
    let mut fixture = Fixture::new(move |ui| {
        let mut first = std::mem::take(&mut text.0);
        shown_before.set(Some(craft_ui::text::TextField::new("Before", craft_ui::contract::Bind::bound(&mut first)).show(ui).response.id));
        text.0 = first;
        let preset = Button::new("Preset").show(ui);
        shown_opener.set(Some(preset.id));
        Menu::new("Presets").opened_by(&preset, Trigger::Press).tab_exits().show(ui, |ui, _| {
            MenuItem::new("Linear").show(ui);
        });
        let mut second = std::mem::take(&mut text.1);
        shown_after.set(Some(craft_ui::text::TextField::new("After", craft_ui::contract::Bind::bound(&mut second)).show(ui).response.id));
        text.1 = second;
    });
    fixture.os(craft_host::target::Os::Mac);
    let mut root = craft_ui::runtime::env::RootEnv::default();
    root.tab_all_controls = false;
    fixture.root(root);
    fixture.settle();
    focus::request(fixture.ctx(), FocusTarget::Id(opener.get().expect("the opener ran")));
    fixture.settle();
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert!(fixture.by_label("Linear").is_some(), "Enter on the focused opener opens the menu");
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    assert!(fixture.by_label("Linear").is_none(), "Tab leaves the menu");
    assert_eq!(fixture.focused_stop().map(|(id, _)| id), after.get(), "Tab goes on to the field after the opener");
}

/// In a fields-only dialog the opener is not a Tab entry; reverse Tab must still use its place between fields.
#[trial]
fn shift_tab_in_a_fields_only_dialog_leaves_the_menu_for_the_field_before_its_opener() {
    let before = Rc::new(Cell::new(None));
    let opener = Rc::new(Cell::new(None));
    let (shown_before, shown_opener) = (before.clone(), opener.clone());
    let mut names = (String::new(), String::new());
    let mut fixture = Fixture::new(move |ui| {
        Popover::new("Preset options", Bind::given(true)).overlay(|_| Overlay::dialog()).show(ui, |ui, _| {
            shown_before.set(Some(TextField::new("Preset name", Bind::bound(&mut names.0)).show(ui).response.id));
            let pick = Button::new("Choose effect").show(ui);
            shown_opener.set(Some(pick.id));
            Menu::new("Effects").opened_by(&pick, Trigger::Press).tab_exits().show(ui, |ui, _| {
                MenuItem::new("Smooth").show(ui);
            });
            TextField::new("Preset notes", Bind::bound(&mut names.1)).show(ui);
        });
    });
    let mut root = craft_ui::runtime::env::RootEnv::default();
    root.dialog_tab = TabReach::Fields;
    fixture.root(root).settle();
    focus::request(fixture.ctx(), FocusTarget::Id(opener.get().expect("the dialog's menu opener")));
    fixture.settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(fixture.by_label("Smooth").is_some(), "the menu is open inside the dialog");
    fixture.key(Key::Tab, Modifiers::SHIFT).settle();
    assert!(fixture.by_label("Smooth").is_none(), "Shift+Tab closes the menu");
    assert_eq!(fixture.focused_stop().map(|(id, _)| id), before.get(), "Shift+Tab lands on the field before the non-field opener");
}

/// A screen reader can send a click for a row from the previous frame after
/// Escape. The fading copy must not act on it or reclaim the opener's focus.
#[trial]
fn a_dismissed_menu_ignores_an_access_click_while_painting_its_exit() {
    use craft_behavior::MotionMode;
    use craft_ui::testing::focus::{AccessActionKind, access_request_on};
    use craft_ui::testing::input::key_press;
    let mut rig = rig(false);
    let f = &mut rig.fixture;
    f.motion(MotionMode::Full).settle();
    let row = f.by_label("Linear").expect("the open menu's first entry");
    f.frame(vec![key_press(Key::Escape, Modifiers::NONE)]);
    f.frame(vec![]);
    f.frame(vec![access_request_on(AccessActionKind::Click, &row)]);
    f.settle();
    assert_eq!(rig.ran.get(), 0, "a click after dismissal cannot run a menu command");
    assert!(!rig.menu_open());
    assert_eq!(rig.focused(), rig.opener.get());
}

/// The body author needs to know which passes are only for painting the closing menu.
#[trial]
fn the_menu_body_reports_the_exit_while_its_rows_are_fading() {
    use craft_behavior::MotionMode;
    use craft_ui::testing::input::key_press;
    let exiting = Rc::new(Cell::new(false));
    let observed = exiting.clone();
    let mut f = Fixture::new(move |ui| {
        let opener = Button::new("Presets").show(ui);
        Menu::new("Interpolation").opened_by(&opener, Trigger::Press).show(ui, |ui, cx| {
            observed.set(observed.get() || cx.is_exiting());
            let _ = MenuItem::new("Linear").show(ui);
        });
    });
    f.motion(MotionMode::Full).settle();
    let opener = f.by_label("Presets").expect("opener");
    f.click(&opener).settle();
    assert!(f.by_label("Linear").is_some());
    assert!(!exiting.get());
    f.frame(vec![key_press(Key::Escape, Modifiers::NONE)]).settle();
    assert!(exiting.get(), "closing passes must identify themselves to the body");
}

/// A dismissed menu that keeps fading: Escape, then `gap` frames with nothing, so the request arrives in a pass that
/// draws the exiting copy (`gap` 0) or after the router already knows its nodes as exiting (`gap` 1).
fn dismiss(f: &mut Fixture, gap: usize) {
    use craft_ui::testing::input::key_press;
    f.frame(vec![key_press(Key::Escape, Modifiers::NONE)]);
    for _ in 0..gap {
        f.frame(vec![]);
    }
}

/// A numeric request for a slider in a closing menu changes no binding: SetValue, which the router stores outside
/// the item list, and Increment and Decrement, which it stores as scalar moves.
#[trial]
fn a_dismissed_menu_ignores_numeric_access_requests_on_its_slider() {
    use craft_behavior::MotionMode;
    use craft_ui::testing::focus::{AccessActionKind, access_request, set_value};
    for gap in 0..2 {
        for request in 0..3 {
            let value = Rc::new(Cell::new(2.0_f64));
            let slider = Rc::new(Cell::new(Id::NULL));
            let (held, seen) = (value.clone(), slider.clone());
            let mut f = Fixture::new(move |ui| {
                let opener = Button::new("Presets").show(ui);
                Menu::new("Levels").opened_by(&opener, Trigger::Press).show(ui, |ui, _| {
                    let mut current = held.get();
                    seen.set(Slider::new(Bind::bound(&mut current), 0.0..=10.0).label("Level").show(ui).response.id);
                    held.set(current);
                });
            });
            f.motion(MotionMode::Full).settle();
            let opener = f.by_label("Presets").expect("opener");
            f.click(&opener).settle();
            assert!(f.by_label("Level").is_some(), "the menu is open");
            dismiss(&mut f, gap);
            let id = slider.get();
            let event = match request {
                0 => set_value(id, 7.0),
                1 => access_request(AccessActionKind::Increment, id),
                _ => access_request(AccessActionKind::Decrement, id),
            };
            f.frame(vec![event]).settle();
            assert_eq!(value.get(), 2.0, "request {request} after {gap} idle frames leaves the binding alone");
        }
    }
}

/// A click for an unselected radio button of a closing menu leaves its group's selection alone.
#[trial]
fn a_dismissed_menu_ignores_an_access_click_on_a_radio_button() {
    use craft_behavior::MotionMode;
    use craft_ui::testing::focus::{AccessActionKind, access_request_on};
    for gap in 0..2 {
        let value = Rc::new(Cell::new(1_u8));
        let held = value.clone();
        let mut f = Fixture::new(move |ui| {
            let opener = Button::new("Presets").show(ui);
            Menu::new("Units").opened_by(&opener, Trigger::Press).show(ui, |ui, _| {
                let mut current = held.get();
                RadioGroup::new("Unit", Bind::bound(&mut current)).show(ui, |ui, _| {
                    Radio::new(1_u8).label("Pixels").show(ui);
                    Radio::new(2_u8).label("Points").show(ui);
                });
                held.set(current);
            });
        });
        f.motion(MotionMode::Full).settle();
        let opener = f.by_label("Presets").expect("opener");
        f.click(&opener).settle();
        let points = f.by_label("Points").expect("the unselected radio button");
        dismiss(&mut f, gap);
        f.frame(vec![access_request_on(AccessActionKind::Click, &points)]).settle();
        assert_eq!(value.get(), 1, "a click after {gap} idle frames leaves the selection alone");
    }
}

/// While a dismissed menu fades, a Focus or Click for its old row does not take the focus back from the control the
/// user moved to.
#[trial]
fn a_dismissed_menu_does_not_pull_focus_back_on_a_stale_access_request() {
    use craft_behavior::MotionMode;
    use craft_ui::testing::focus::{AccessActionKind, access_request_on};
    for kind in [AccessActionKind::Focus, AccessActionKind::Click] {
        let mut rig = rig(false);
        let f = &mut rig.fixture;
        f.motion(MotionMode::Full).settle();
        let row = f.by_label("Linear").expect("the open menu's first entry");
        dismiss(f, 0);
        focus::request(f.ctx(), FocusTarget::Id(rig.after.get().expect("the After button ran")));
        f.frame(vec![]);
        f.frame(vec![access_request_on(kind, &row)]);
        f.settle();
        assert_eq!(rig.ran.get(), 0);
        assert!(!rig.menu_open());
        assert_eq!(rig.focused(), rig.after.get(), "{kind:?} for the old row leaves the focus on After");
    }
}
