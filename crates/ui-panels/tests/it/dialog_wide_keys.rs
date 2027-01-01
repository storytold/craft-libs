//! `#[command(whole_dialog)]`: the keys of a panel's command set work from everywhere in the dialog the panel is in,
//! and not from another dialog.

use std::cell::Cell;
use std::rc::Rc;

use craft_ui::buttons::Button;
use craft_ui::contract::{CommandSet, Show as _, ShowContainer as _};
use craft_ui::dialog::Dialog;
use craft_ui::layout_components::Stack;
use craft_ui::runtime::commands::{Commands as _, FireSource, fire, focus_within};
use craft_ui::runtime::env::{AltCodeKeys, RootEnv};
use craft_ui::runtime::focus::DialogFocus;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::windows::Windows;
use egui::{Key, Modifiers, Ui, ViewportBuilder, ViewportId, ViewportInfo};

/// Alt+3 in the whole dialog.
#[derive(Clone, Copy, CommandSet)]
#[command(prefix = "trialWide", scope = "trialWide", whole_dialog)]
enum Wide {
    #[command(modal = "in_dialogs", label = "Wide", default = "Alt+3")]
    Pick,
}

/// Alt+3 in its own panel only.
#[derive(Clone, Copy, CommandSet)]
#[command(prefix = "trialNear", scope = "trialNear")]
enum Near {
    #[command(modal = "in_dialogs", label = "Near", default = "Alt+3")]
    Pick,
}

/// How many times each panel took Alt+3.
#[derive(Clone, Default)]
struct Taken {
    wide: Rc<Cell<u32>>,
    near: Rc<Cell<u32>>,
}

impl Taken {
    /// The new counts since the last call.
    fn take(&self) -> (u32, u32) {
        (self.wide.take(), self.near.take())
    }
}

/// A panel named `name` with one button, which counts the commands of `S` it takes.
fn panel<S: CommandSet>(ui: &mut Ui, name: &'static str, taken: &Cell<u32>) {
    Stack::new().command_scope(S::SCOPE).show(ui, |ui, cx| {
        while cx.take_command::<S>().is_some() {
            taken.set(taken.get() + 1);
        }
        Button::new(name).show(ui);
    });
}

fn footer() -> [FooterButton; 2] {
    [FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Auto", DialogRole::Other).stays_open(true)]
}

fn alt_3(fixture: &mut Fixture, taken: &Taken) -> (u32, u32) {
    fixture.key(Key::Num3, Modifiers::ALT).settle();
    taken.take()
}

/// `body` in a window where Alt with a digit of the main row is a shortcut and not an Alt code.
fn window(body: impl FnMut(&mut Ui) + 'static) -> Fixture {
    let mut fixture = Fixture::new(body);
    fixture.root(RootEnv::default().alt_code_keys(AltCodeKeys::Keypad)).idle(6);
    fixture
}

/// What each panel takes with the focus on the button `at`.
fn at(fixture: &mut Fixture, taken: &Taken, at: &str) -> (u32, u32) {
    let button = fixture.by_label(at).unwrap_or_else(|| panic!("{at} is shown"));
    for _ in 0..12 {
        if fixture.tree().focused_key() == button.node {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE).settle();
    }
    assert_eq!(fixture.tree().focused_key(), button.node, "Tab reaches {at}");
    taken.take();
    alt_3(fixture, taken)
}

#[trial]
fn whole_dialog_keys_work_from_every_part_of_the_dialog_and_a_nearer_panel_keeps_its_own() {
    for modeless in [false, true] {
        let taken = Taken::default();
        let seen = taken.clone();
        let mut fixture = window(move |ui| {
            let dialog = Dialog::new("Levels").buttons(footer());
            let dialog = if modeless { dialog.modeless() } else { dialog };
            dialog.show(ui, |ui, _| {
                panel::<Wide>(ui, "Wide panel", &seen.wide);
                panel::<Near>(ui, "Near panel", &seen.near);
                Button::new("Beside").show(ui);
            });
        });
        for part in ["Wide panel", "Beside", "Auto"] {
            assert_eq!(at(&mut fixture, &taken, part), (1, 0), "modeless {modeless}, from {part}");
        }
        assert_eq!(at(&mut fixture, &taken, "Near panel"), (0, 1), "modeless {modeless}: a panel around the focus takes its own key");
    }
}

#[trial]
fn whole_dialog_keys_stay_in_their_own_dialog() {
    for modeless in [false, true] {
        let taken = Taken::default();
        let seen = taken.clone();
        let mut fixture = window(move |ui| {
            // The panel in the window, under a dialog with one of its own, under a dialog without.
            panel::<Wide>(ui, "Window panel", &seen.near);
            Dialog::new("First").buttons([FooterButton::new("Keep", DialogRole::Other).stays_open(true)]).show(ui, |ui, _| {
                panel::<Wide>(ui, "Dialog panel", &seen.wide);
                let second = Dialog::new("Second").buttons(footer());
                let second = if modeless { second.modeless() } else { second };
                second.show(ui, |ui, _| {
                    Button::new("Inner").show(ui);
                });
            });
        });
        for part in ["Inner", "Auto"] {
            assert_eq!(at(&mut fixture, &taken, part), (0, 0), "modeless {modeless}, from {part} of the dialog on top");
        }
    }
}

#[trial]
fn the_first_of_two_panels_takes_a_whole_dialog_key_pressed_outside_both() {
    let taken = Taken::default();
    let seen = taken.clone();
    let mut fixture = window(move |ui| {
        Dialog::new("Levels").buttons(footer()).show(ui, |ui, _| {
            panel::<Wide>(ui, "First panel", &seen.wide);
            panel::<Wide>(ui, "Second panel", &seen.near);
        });
    });
    assert_eq!(at(&mut fixture, &taken, "Auto"), (1, 0));
    assert_eq!(at(&mut fixture, &taken, "Second panel"), (0, 1), "the panel around the focus");
}

#[trial]
fn whole_dialog_keys_work_in_a_dialog_that_opens_with_nothing_focused() {
    let taken = Taken::default();
    let seen = taken.clone();
    let mut fixture = Fixture::new(move |ui| {
        Dialog::new("Levels").buttons(footer()).show(ui, |ui, _| {
            panel::<Wide>(ui, "Wide panel", &seen.wide);
            panel::<Near>(ui, "Near panel", &seen.near);
        });
    });
    let mut root = RootEnv::default().alt_code_keys(AltCodeKeys::Keypad);
    root.dialog_focus = DialogFocus::Unfocused;
    fixture.root(root).idle(6);
    assert_eq!(fixture.focused_stop(), None, "the dialog opens with nothing focused");
    assert_eq!(alt_3(&mut fixture, &taken), (1, 0));
}

/// The keys reach the panel from the footer, but the focus is not inside it.
#[trial]
fn a_whole_dialog_panel_holds_the_focus_only_when_it_is_inside() {
    for modeless in [false, true] {
        let within = Rc::new(Cell::new(None));
        let seen = Rc::clone(&within);
        let taken = Taken::default();
        let counted = taken.clone();
        let mut fixture = window(move |ui| {
            let dialog = Dialog::new("Levels").buttons(footer());
            let dialog = if modeless { dialog.modeless() } else { dialog };
            dialog.show(ui, |ui, _| {
                let ctx = ui.ctx().clone();
                Stack::new().command_scope(Wide::SCOPE).show(ui, |ui, cx| {
                    seen.set(Some(focus_within(&ctx, cx.resolved.id)));
                    while cx.take_command::<Wide>().is_some() {
                        counted.wide.set(counted.wide.get() + 1);
                    }
                    Button::new("Wide panel").show(ui);
                });
            });
        });
        for (part, inside) in [("Wide panel", true), ("Auto", false)] {
            assert_eq!(at(&mut fixture, &taken, part), (1, 0), "modeless {modeless}, from {part}");
            assert_eq!(within.get(), Some(inside), "modeless {modeless}, from {part}");
        }
    }
}

/// A native menu's click runs in the main window's pass while the user works in a dialog of another window.
#[trial]
fn a_menu_click_reaches_the_panel_of_the_dialog_on_top_in_another_window() {
    let child = ViewportId::from_hash_of("window with the dialogs");
    for modeless in [false, true] {
        let windows = Windows::new();
        let focused = |on| ViewportInfo { focused: Some(on), ..ViewportInfo::default() };
        windows.root_info(focused(false));
        windows.child_info(focused(true));
        let (lower, upper) = (Cell::new(0), Cell::new(0));
        let inside = Cell::new(false);
        let frame = |key: Option<Key>, click: bool| {
            let events = key.map(|key| key_press(key, Modifiers::NONE)).into_iter().collect();
            windows.frame(Vec::new(), events, |ui| {
                if click {
                    assert!(fire(ui.ctx(), Wide::Pick, FireSource::Menu), "modeless {modeless}: the menu row is enabled");
                }
                ui.ctx().show_viewport_immediate(child, ViewportBuilder::default(), |ui, _| {
                    let dialog = |title: &'static str| {
                        let dialog = Dialog::new(title).buttons(footer());
                        if modeless { dialog.modeless() } else { dialog }
                    };
                    dialog("Lower").show(ui, |ui, _| panel::<Wide>(ui, "Lower panel", &lower));
                    dialog("Upper").show(ui, |ui, _| {
                        let ctx = ui.ctx().clone();
                        Stack::new().command_scope(Wide::SCOPE).show(ui, |ui, cx| {
                            inside.set(focus_within(&ctx, cx.resolved.id));
                            while cx.take_command::<Wide>().is_some() {
                                upper.set(upper.get() + 1);
                            }
                            Button::new("Upper panel").show(ui);
                        });
                    });
                });
            });
        };
        let settle = || (0..4).for_each(|_| frame(None, false));
        settle();
        let mut outside = 0;
        for stop in 0..4 {
            frame(None, true);
            settle();
            assert_eq!((lower.take(), upper.take()), (0, 1), "modeless {modeless}, stop {stop}, focus in the panel: {}", inside.get());
            outside += u32::from(!inside.get());
            frame(Some(Key::Tab), false);
            settle();
        }
        assert!(outside > 0, "modeless {modeless}: Tab leaves the panel for the footer");
    }
}
