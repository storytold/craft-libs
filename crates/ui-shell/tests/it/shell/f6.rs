//! F6 through the app shell: the pane move visits the shell's slots in their order, then the body, then wraps, with the
//! slots replaying their last run.

use craft_ui::buttons::Button;
use craft_ui::contract::{Props as _, ShellPane, Show as _, ShowContainer as _};
use craft_ui::runtime::env::WindowKey;
use craft_ui::shell::{AppShell, ShellRegion, Slot};
use craft_ui::testing::focus::{egui_focused, key_release};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Frames, trial};
use egui::{Id, Key, Modifiers, Ui};
use std::cell::RefCell;
use std::rc::Rc;

/// The key the trial gives the body pane beside the slot keys.
const BODY: &str = "body";

/// What the shell showed: the id of the one button in each pane, as the pane's last run showed it, and the slot keys in
/// the order the shell laid them out in its last pass.
#[derive(Default)]
struct Seen {
    buttons: Vec<(&'static str, Id)>,
    order: Vec<&'static str>,
}

impl Seen {
    /// The pane whose button has egui focus.
    fn pane_of(&self, focused: Option<Id>) -> Option<&'static str> {
        let focused = focused?;
        self.buttons.iter().find(|(_, id)| *id == focused).map(|(key, _)| *key)
    }
}

/// A shell with a versioned slot at every edge, added out of the shell's order (end before start, a bottom slot before
/// a top one), each holding one button, and a body holding one button.
fn shell(seen: &Rc<RefCell<Seen>>) -> impl FnMut(&mut Ui) {
    let seen = Rc::clone(seen);
    move |ui: &mut Ui| {
        let buttons = RefCell::new(Vec::new());
        let button = |ui: &mut Ui, key: &'static str| {
            let id = Button::new(key).show(ui).response.id;
            buttons.borrow_mut().push((key, id));
        };
        let shown = AppShell::new(WindowKey::main())
            .end(Slot::new("inspector"), |_| Some(0), |ui, _, _: &mut ()| button(ui, "inspector"))
            .status(true, |_| Some(0), |ui, _, _| button(ui, "status"))
            .start(Slot::new("tools"), |_| Some(0), |ui, _, _| button(ui, "tools"))
            .options_bar(true, |_| Some(0), |ui, _, _| button(ui, "options"))
            .body(|ui, _, _| button(ui, BODY))
            .show(ui, &mut ());
        let mut seen = seen.borrow_mut();
        // A replayed slot shows the button of its last run, with that run's id.
        for (key, id) in buttons.into_inner() {
            seen.buttons.retain(|(kept, _)| *kept != key);
            seen.buttons.push((key, id));
        }
        seen.order = shown.regions.slots.iter().map(|(key, _)| *key).collect();
    }
}

/// A press of F6 with `mods` and the frame after it, in which the move's focus lands: the pane that has the focus then.
fn f6(frames: &mut Frames, show: &mut impl FnMut(&mut Ui), seen: &RefCell<Seen>, mods: Modifiers) -> Option<&'static str> {
    frames.frame(vec![key_press(Key::F6, mods)], &mut *show);
    frames.frame(Vec::new(), &mut *show);
    seen.borrow().pane_of(egui_focused(&frames.ctx))
}

/// From nothing focused, F6 visits every slot in the shell's layout order (the F6 order `AppShell` documents), then
/// the body, then wraps to the first slot; Shift+F6 walks the same cycle backwards.
#[trial]
fn f6_cycles_the_slots_the_panes_and_the_body_and_wraps() {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut show = shell(&seen);
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let mut cycle: Vec<&'static str> = seen.borrow().order.clone();
    assert_eq!(cycle.len(), 4, "every slot shows: {cycle:?}");
    cycle.push(BODY);
    assert_eq!(seen.borrow().pane_of(egui_focused(&frames.ctx)), None, "nothing has the focus before F6");

    let forward: Vec<Option<&'static str>> = (0..cycle.len()).map(|_| f6(&mut frames, &mut show, &seen, Modifiers::NONE)).collect();
    assert_eq!(forward, cycle.iter().copied().map(Some).collect::<Vec<_>>(), "F6 visits the slots in the shell's order, then the body");
    assert_eq!(f6(&mut frames, &mut show, &seen, Modifiers::NONE), Some(cycle[0]), "F6 past the body wraps to the first slot");

    let backward: Vec<Option<&'static str>> = (0..cycle.len()).map(|_| f6(&mut frames, &mut show, &seen, Modifiers::SHIFT)).collect();
    // From the first slot Shift+F6 wraps to the body and walks back to the first slot.
    let reversed: Vec<Option<&'static str>> = cycle.iter().rev().copied().map(Some).collect();
    assert_eq!(backward, reversed, "Shift+F6 walks the cycle backwards, wrapping from the first slot to the body");
}

/// A shown slot can have no eligible stop, for example while all its commands are disabled.
#[trial]
fn f6_skips_a_shown_pane_with_no_eligible_stop_in_both_directions() {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        let button = |ui: &mut Ui, key: &'static str| {
            let id = Button::new(key).show(ui).response.id;
            let mut seen = seen.borrow_mut();
            seen.buttons.retain(|(previous, _)| *previous != key);
            seen.buttons.push((key, id));
        };
        AppShell::new(WindowKey::main())
            .top(Slot::new("first"), |_| Some(0), |ui, _, _: &mut ()| button(ui, "first"))
            .top(
                Slot::new("disabled"),
                |_| Some(0),
                |ui, _, _| {
                    Button::new("Unavailable").enabled(false).show(ui);
                },
            )
            .body(|ui, _, _| button(ui, BODY))
            .show(ui, &mut ());
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    assert_eq!(f6(&mut frames, &mut show, &seen, Modifiers::NONE), Some("first"));
    assert_eq!(f6(&mut frames, &mut show, &seen, Modifiers::NONE), Some(BODY));
    assert_eq!(f6(&mut frames, &mut show, &seen, Modifiers::SHIFT), Some("first"));
}

#[trial]
fn f6_uses_explicit_order_and_preserves_native_button_focus() {
    use craft_ui::docking::{DockGroup, PanelKey, PanelTitle, Titles};
    use craft_ui::runtime::focus::{focus_in_scope, order_pane};
    use craft_ui::sections::Panel;
    let dock_id = std::cell::Cell::new(None);
    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        let button = |ui: &mut Ui, key: &'static str| {
            let response = ui.button(key);
            let mut seen = seen.borrow_mut();
            seen.buttons.retain(|(previous, _)| *previous != key);
            seen.buttons.push((key, response.id));
        };
        AppShell::new(WindowKey::main())
            .top(
                Slot::new("later"),
                |_| Some(0),
                |ui, _, _: &mut ()| {
                    order_pane(ui, 30);
                    button(ui, "later");
                },
            )
            .body(|ui, _, _| {
                let area = ui.available_rect_before_wrap();
                ShellRegion::pane(ShellPane::new("nested").at(area)).show(ui, |ui, _| {
                    order_pane(ui, 10);
                    let area = ui.available_rect_before_wrap();
                    let top = egui::Rect::from_min_max(area.min, egui::pos2(area.right(), area.center().y));
                    let bottom = egui::Rect::from_min_max(egui::pos2(area.left(), area.center().y), area.max);
                    Panel::new("Wrapped").show_at(ui, top, |ui, _| {
                        let _ = ui.add_enabled(false, egui::Button::new("Disabled"));
                        button(ui, BODY);
                    });
                    let key = PanelKey::new(1);
                    let panels = Titles::from_content(vec![PanelTitle::new(key, "Dock")]);
                    let output = DockGroup::new(1usize, panels, key).minimized().show_at(ui, bottom, |_, _| {});
                    dock_id.set(Some(output.output.response.id));
                    craft_ui::layout::measure_slot(ui, 50.0, |ui| order_pane(ui, 50));
                });
            })
            .show(ui, &mut ());
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    assert_eq!(f6(&mut frames, &mut show, &seen, Modifiers::NONE), Some(BODY));
    assert_eq!(f6(&mut frames, &mut show, &seen, Modifiers::NONE), Some("later"));
    f6(&mut frames, &mut show, &seen, Modifiers::NONE);
    assert_eq!(focus_in_scope(&frames.ctx, dock_id.get().expect("visible dock group")), Some(true));
    assert_eq!(f6(&mut frames, &mut show, &seen, Modifiers::SHIFT), Some("later"));
    assert_eq!(f6(&mut frames, &mut show, &seen, Modifiers::SHIFT), Some(BODY));
}

#[trial]
fn f6_uses_a_local_arrival_when_a_roving_group_spans_ranked_panes() {
    use craft_behavior::{NavShape, Roving};
    use craft_ui::layout_components::Row;
    use craft_ui::runtime::focus::order_pane;

    let visible = std::cell::Cell::new([egui::Rect::NOTHING; 2]);
    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        AppShell::new(WindowKey::main())
            .body(|ui, _, _: &mut ()| {
                Row::new().fill().roving(Roving::new(NavShape::Flat)).show(ui, |ui, _| {
                    let room = ui.max_rect();
                    for (index, (name, rank)) in [("First", 10), ("Second", 20)].into_iter().enumerate() {
                        let origin = room.min + egui::vec2(160.0 * index as f32, 0.0);
                        let area = egui::Rect::from_min_size(origin, egui::vec2(140.0, 100.0));
                        ShellRegion::pane(ShellPane::new(name).at(area)).show(ui, |ui, _| {
                            order_pane(ui, rank);
                            let response = Button::new(name).show(ui).response;
                            if !ui.is_sizing_pass() && !craft_ui::runtime::measure::active(ui.ctx()) {
                                let mut rectangles = visible.get();
                                rectangles[index] = ui.clip_rect().intersect(response.rect);
                                visible.set(rectangles);
                            }
                            let id = response.id;
                            let mut seen = seen.borrow_mut();
                            seen.buttons.retain(|(previous, _)| *previous != name);
                            seen.buttons.push((name, id));
                        });
                    }
                });
            })
            .show(ui, &mut ());
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let [first, second] = visible.get();
    assert!(first.is_positive() && second.is_positive() && first.right() < second.left(), "{first:?}, {second:?}");
    assert_eq!(f6(&mut frames, &mut show, &seen, Modifiers::NONE), Some("First"));
    assert_eq!(f6(&mut frames, &mut show, &seen, Modifiers::NONE), Some("Second"));
    assert_eq!(f6(&mut frames, &mut show, &seen, Modifiers::SHIFT), Some("First"));
}

/// The unranked panes inside a ranked pane share its place in the order, and each stays a stop of its own.
#[trial]
fn f6_visits_each_unranked_child_of_a_ranked_pane() {
    use craft_ui::runtime::focus::order_pane;

    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        let button = |ui: &mut Ui, name| {
            let id = Button::new(name).show(ui).response.id;
            let mut seen = seen.borrow_mut();
            seen.buttons.retain(|(previous, _)| *previous != name);
            seen.buttons.push((name, id));
        };
        AppShell::new(WindowKey::main())
            .top(Slot::new("later"), |_| None, |ui, _, _: &mut ()| button(ui, "later"))
            .body(|ui, _, _| {
                order_pane(ui, 10);
                let first = egui::Rect::from_min_size(ui.max_rect().min, egui::vec2(200.0, 100.0));
                let second = first.translate(egui::vec2(220.0, 0.0));
                ShellRegion::pane(ShellPane::new("first").at(first)).show(ui, |ui, _| button(ui, "First"));
                ShellRegion::pane(ShellPane::new("second").at(second)).show(ui, |ui, _| button(ui, "Second"));
            })
            .show(ui, &mut ());
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let forward = [(); 4].map(|()| f6(&mut frames, &mut show, &seen, Modifiers::NONE));
    assert_eq!(forward, [Some("First"), Some("Second"), Some("later"), Some("First")]);
    let backward = [(); 3].map(|()| f6(&mut frames, &mut show, &seen, Modifiers::SHIFT));
    assert_eq!(backward, [Some("later"), Some("Second"), Some("First")]);
}

#[trial]
fn f6_reverse_visits_an_unranked_child_only_once() {
    use craft_ui::runtime::focus::order_pane;

    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        let button = |ui: &mut Ui, name| {
            let id = Button::new(name).show(ui).response.id;
            let mut seen = seen.borrow_mut();
            seen.buttons.retain(|(previous, _)| *previous != name);
            seen.buttons.push((name, id));
        };
        AppShell::new(WindowKey::main())
            .body(|ui, _, _: &mut ()| {
                let room = ui.max_rect();
                let left = egui::Rect::from_min_size(room.min, egui::vec2(200.0, 100.0));
                let right = left.translate(egui::vec2(220.0, 0.0));
                ShellRegion::pane(ShellPane::new("parent").at(left)).show(ui, |ui, _| {
                    ShellRegion::pane(ShellPane::new("child").at(left)).show(ui, |ui, _| button(ui, "Child"));
                });
                ShellRegion::pane(ShellPane::new("ranked").at(right)).show(ui, |ui, _| {
                    order_pane(ui, 10);
                    button(ui, "Ranked");
                });
            })
            .show(ui, &mut ());
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    assert_eq!(f6(&mut frames, &mut show, &seen, Modifiers::NONE), Some("Ranked"));
    assert_eq!(f6(&mut frames, &mut show, &seen, Modifiers::NONE), Some("Child"));
    assert_eq!(f6(&mut frames, &mut show, &seen, Modifiers::SHIFT), Some("Ranked"));
}

#[trial]
fn f6_visits_a_standalone_floating_group_after_ranked_panes() {
    use craft_ui::docking::FloatingGroup;
    use craft_ui::runtime::env::RootEnv;
    use craft_ui::runtime::focus::order_pane;
    use craft_ui::runtime::frame::FrameInput;

    let spoken = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        let button = |ui: &mut Ui, name| {
            let id = Button::new(name).show(ui).response.id;
            let mut seen = seen.borrow_mut();
            seen.buttons.retain(|(previous, _)| *previous != name);
            seen.buttons.push((name, id));
        };
        AppShell::new(WindowKey::main())
            .top(
                Slot::new("toolbar"),
                |_| None,
                |ui, _, _: &mut ()| {
                    order_pane(ui, 20);
                    button(ui, "Toolbar");
                },
            )
            .body(|ui, _, _| {
                order_pane(ui, 10);
                button(ui, BODY);
                let rect = egui::Rect::from_min_size(egui::pos2(250.0, 150.0), egui::vec2(200.0, 140.0));
                FloatingGroup::new("Floating Tools", rect).actions([]).show_group(ui, |ui, _| button(ui, "Floating"));
            })
            .show(ui, &mut ());
    };
    let mut frames = Frames::new();
    let output = Rc::clone(&spoken);
    frames.app_input(move |_, frame| {
        output.borrow_mut().extend(frame.announcements);
        FrameInput::new(RootEnv::default())
    });
    frames.idle(4, &mut show);
    assert_eq!(f6(&mut frames, &mut show, &seen, Modifiers::NONE), Some(BODY));
    assert_eq!(f6(&mut frames, &mut show, &seen, Modifiers::NONE), Some("Toolbar"));
    assert_eq!(f6(&mut frames, &mut show, &seen, Modifiers::NONE), Some("Floating"));
    assert!(spoken.borrow().iter().any(|label| label == "Floating Tools"));
    assert_eq!(f6(&mut frames, &mut show, &seen, Modifiers::SHIFT), Some("Toolbar"));
}

/// The window cycle passes over a window behind the shown one that turns out to hold no stop, both ways, and goes on to
/// the next one. The other pane has one stop. It announces only the window it enters.
#[trial]
fn ctrl_f6_passes_over_a_hidden_window_whose_controls_are_disabled() {
    use craft_ui::runtime::focus::{PaneWindow, pane_windows, take_brought};
    use craft_ui::runtime::frame::take_output;
    use craft_ui::sections::Panel;

    const NAMES: [&str; 3] = ["First", "Empty", "Third"];
    let owner = Id::unique("the owner of three windows");
    let seen = Rc::new(RefCell::new(Seen::default()));
    let front = std::cell::Cell::new(0_usize);
    let mut show = |ui: &mut Ui| {
        if let Some(key) = take_brought(ui.ctx(), owner) {
            front.set(usize::try_from(key).expect("a key of the three windows"));
        }
        let mut seen = seen.borrow_mut();
        seen.buttons.clear();
        let (top, bottom) = ui.max_rect().split_top_bottom_at_fraction(0.5);
        Panel::new("Windows").show_at(ui, top, |ui, _| {
            let windows = NAMES.iter().zip(0..).map(|(name, key)| PaneWindow::new(key, *name)).collect();
            pane_windows(ui.ctx(), owner, windows, front.get() as u64);
            let name = NAMES[front.get()];
            seen.buttons.push((name, Button::new(name).enabled(name != "Empty").show(ui).response.id));
        });
        Panel::new("Other").show_at(ui, bottom, |ui, _| {
            seen.buttons.push(("Other", Button::new("Other").show(ui).response.id));
        });
    };
    let mut frames = Frames::new();
    frames.idle(4, &mut show);
    take_output(&frames.ctx);
    let ways = [Modifiers::CTRL, Modifiers::CTRL, Modifiers::CTRL | Modifiers::SHIFT];
    let landed = ways.map(|mods| {
        frames.frame(vec![key_press(Key::F6, mods)], &mut show);
        // The app takes the frame's output, which moves the keyboard on to the next window.
        let mut said = take_output(&frames.ctx).announcements;
        frames.idle(4, &mut show);
        said.extend(take_output(&frames.ctx).announcements);
        frames.frame(vec![key_release(Key::F6, mods)], &mut show);
        (seen.borrow().pane_of(egui_focused(&frames.ctx)), said)
    });
    assert_eq!(landed, ["First", "Third", "First"].map(|name| (Some(name), vec![name.to_owned()])));
}

/// The app moves the focus in the pass that the window cycle shows a window in, the one it was asked for or the one it
/// goes on to: the focus stays where the app put it, and the window is not announced.
#[trial]
fn a_focus_request_in_the_pass_of_a_window_cycle_keeps_the_focus() {
    use craft_ui::runtime::focus::{FocusTarget, PaneWindow, pane_windows, request, take_brought};
    use craft_ui::runtime::frame::take_output;
    use craft_ui::sections::Panel;

    for names in [["First", "Empty", "Third"], ["First", "Third", "Fourth"]] {
        let owner = Id::unique("the owner of three windows");
        let seen = Rc::new(RefCell::new(Seen::default()));
        let (front, asked) = (std::cell::Cell::new(0_usize), std::cell::Cell::new(0));
        let mut show = |ui: &mut Ui| {
            let brought = take_brought(ui.ctx(), owner);
            if let Some(key) = brought {
                front.set(usize::try_from(key).expect("a key of the three windows"));
            }
            let mut seen = seen.borrow_mut();
            seen.buttons.clear();
            let (top, bottom) = ui.max_rect().split_top_bottom_at_fraction(0.5);
            Panel::new("Windows").show_at(ui, top, |ui, _| {
                let windows = names.iter().zip(0..).map(|(name, key)| PaneWindow::new(key, *name)).collect();
                pane_windows(ui.ctx(), owner, windows, front.get() as u64);
                let name = names[front.get()];
                seen.buttons.push((name, Button::new(name).enabled(name != "Empty").show(ui).response.id));
            });
            Panel::new("Other").show_at(ui, bottom, |ui, _| {
                let other = Button::new("Other").show(ui).response.id;
                seen.buttons.push(("Other", other));
                if brought.is_some() && names[front.get()] == "Third" {
                    asked.set(asked.get() + 1);
                    request(ui.ctx(), FocusTarget::Id(other));
                }
            });
        };
        let mut frames = Frames::new();
        frames.idle(4, &mut show);
        take_output(&frames.ctx);
        frames.frame(vec![key_press(Key::F6, Modifiers::CTRL)], &mut show);
        take_output(&frames.ctx);
        frames.idle(4, &mut show);
        frames.frame(vec![key_release(Key::F6, Modifiers::CTRL)], &mut show);
        assert_eq!(seen.borrow().pane_of(egui_focused(&frames.ctx)), Some("First"), "CONTROL: {names:?}");
        take_output(&frames.ctx);
        frames.frame(vec![key_press(Key::F6, Modifiers::CTRL)], &mut show);
        let mut said = take_output(&frames.ctx).announcements;
        frames.idle(4, &mut show);
        said.extend(take_output(&frames.ctx).announcements);
        assert_eq!(asked.get(), 1, "{names:?}: the cycle showed the window once");
        assert_eq!((seen.borrow().pane_of(egui_focused(&frames.ctx)), said), (Some("Other"), vec![]), "{names:?}");
    }
}

/// The window cycle passes over the last window of a pane, which holds no stop, and goes on to the pane after it in the
/// next pass. That pane is announced once the focus stays there, and not when the app moves the focus in that pass.
#[trial]
fn a_pane_the_window_cycle_goes_on_to_is_announced_only_when_it_keeps_the_focus() {
    use craft_ui::docking::FloatingGroup;
    use craft_ui::runtime::focus::{FocusTarget, PaneWindow, pane_windows, request, take_brought};
    use craft_ui::runtime::frame::take_output;
    use craft_ui::sections::Panel;
    use std::cell::Cell;

    const NAMES: [&str; 2] = ["First", "Empty"];
    let landed = [(false, false), (true, false), (false, true)].map(|(asks, hides)| {
        let owner = Id::unique("the owner of two windows");
        let seen = Rc::new(RefCell::new(Seen::default()));
        let (front, passed, asked) = (Cell::new(0_usize), Cell::new(false), Cell::new(0));
        let mut show = |ui: &mut Ui| {
            // The pass after the one that brought the empty window forward.
            let goes_on = passed.replace(false);
            if let Some(key) = take_brought(ui.ctx(), owner) {
                front.set(usize::try_from(key).expect("a key of the two windows"));
                passed.set(front.get() == 1);
            }
            let mut seen = seen.borrow_mut();
            seen.buttons.clear();
            let (top, rest) = ui.max_rect().split_top_bottom_at_fraction(0.4);
            let (middle, bottom) = rest.split_top_bottom_at_fraction(0.5);
            Panel::new("Windows").show_at(ui, top, |ui, _| {
                let windows = NAMES.iter().zip(0..).map(|(name, key)| PaneWindow::new(key, *name)).collect();
                pane_windows(ui.ctx(), owner, windows, front.get() as u64);
                let name = NAMES[front.get()];
                seen.buttons.push((name, Button::new(name).enabled(name != "Empty").show(ui).response.id));
            });
            // A panel has no name to announce, and a floating group has its title.
            if !(hides && goes_on) {
                FloatingGroup::new("Next", middle).actions([]).show_group(ui, |ui, _| {
                    seen.buttons.push(("Next", Button::new("Next").show(ui).response.id));
                });
            }
            Panel::new("Asked").show_at(ui, bottom, |ui, _| {
                seen.buttons.push(("Asked", Button::new("Asked").show(ui).response.id));
            });
            if asks && goes_on {
                asked.set(asked.get() + 1);
                let id = seen.buttons.iter().find(|(name, _)| *name == "Asked").expect("the button to focus").1;
                request(ui.ctx(), FocusTarget::Id(id));
            }
        };
        let mut frames = Frames::new();
        frames.idle(4, &mut show);
        take_output(&frames.ctx);
        frames.frame(vec![key_press(Key::F6, Modifiers::CTRL)], &mut show);
        take_output(&frames.ctx);
        frames.idle(4, &mut show);
        frames.frame(vec![key_release(Key::F6, Modifiers::CTRL)], &mut show);
        assert_eq!(seen.borrow().pane_of(egui_focused(&frames.ctx)), Some("First"), "CONTROL");
        take_output(&frames.ctx);
        frames.frame(vec![key_press(Key::F6, Modifiers::CTRL)], &mut show);
        let mut said = take_output(&frames.ctx).announcements;
        frames.idle(4, &mut show);
        said.extend(take_output(&frames.ctx).announcements);
        let kept = seen.borrow().pane_of(egui_focused(&frames.ctx)) == Some("Next");
        (asked.get(), kept, said)
    });
    // In the last round, the pane is gone from the pass that would give it the focus.
    assert_eq!(landed, [(0, true, vec!["Next".to_owned()]), (1, false, vec![]), (0, false, vec![])]);
}

/// F6 with one pane comes back to the pane the focus is in, and announces it only as the focus enters it.
#[trial]
fn f6_back_to_the_pane_it_left_announces_nothing() {
    use craft_ui::docking::FloatingGroup;
    use craft_ui::runtime::frame::take_output;

    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        let mut seen = seen.borrow_mut();
        seen.buttons.clear();
        let rect = egui::Rect::from_min_size(egui::pos2(50.0, 50.0), egui::vec2(240.0, 240.0));
        FloatingGroup::new("Alone", rect).actions([]).show_group(ui, |ui, _| {
            seen.buttons.push(("Alone", Button::new("Press").show(ui).response.id));
        });
    };
    let mut frames = Frames::new();
    frames.idle(4, &mut show);
    take_output(&frames.ctx);
    let steps = [(); 2].map(|()| {
        let landed = f6(&mut frames, &mut show, &seen, Modifiers::NONE);
        (landed, take_output(&frames.ctx).announcements)
    });
    assert_eq!(steps, [(Some("Alone"), vec!["Alone".to_owned()]), (Some("Alone"), vec![])]);
}

/// A floating group whose controls sit in panels is announced as F6 enters it, and not again as F6 moves between them,
/// with ranked panes and without.
#[trial]
fn f6_announces_a_floating_group_once_when_its_controls_sit_in_panels() {
    let entered = || vec!["Floating Tools".to_owned()];
    let expected =
        [(Some(BODY), vec![]), (Some("One button"), entered()), (Some("Two button"), vec![]), (Some(BODY), vec![]), (Some("Two button"), entered())];
    assert_eq!(floating_panel_steps(true), expected, "a ranked body");
    assert_eq!(floating_panel_steps(false), expected, "no ranks");
}

/// Where F6 lands, four times forward and once backward, and what it announces there, with a floating group of two
/// panels over a body that has a rank when `ranked`.
fn floating_panel_steps(ranked: bool) -> [(Option<&'static str>, Vec<String>); 5] {
    use craft_ui::docking::FloatingGroup;
    use craft_ui::runtime::focus::order_pane;
    use craft_ui::runtime::frame::take_output;
    use craft_ui::sections::Panel;

    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        let button = |ui: &mut Ui, name| {
            let id = Button::new(name).show(ui).response.id;
            let mut seen = seen.borrow_mut();
            seen.buttons.retain(|(previous, _)| *previous != name);
            seen.buttons.push((name, id));
        };
        AppShell::new(WindowKey::main())
            .body(|ui, _, _: &mut ()| {
                if ranked {
                    order_pane(ui, 10);
                }
                button(ui, BODY);
                let rect = egui::Rect::from_min_size(egui::pos2(250.0, 150.0), egui::vec2(240.0, 240.0));
                FloatingGroup::new("Floating Tools", rect).actions([]).show_group(ui, |ui, _| {
                    let (top, bottom) = ui.max_rect().split_top_bottom_at_fraction(0.5);
                    Panel::new("One").show_at(ui, top, |ui, _| button(ui, "One button"));
                    Panel::new("Two").show_at(ui, bottom, |ui, _| button(ui, "Two button"));
                });
            })
            .show(ui, &mut ());
    };
    let mut frames = Frames::new();
    frames.idle(4, &mut show);
    take_output(&frames.ctx);
    [Modifiers::NONE, Modifiers::NONE, Modifiers::NONE, Modifiers::NONE, Modifiers::SHIFT].map(|mods| {
        let landed = f6(&mut frames, &mut show, &seen, mods);
        (landed, take_output(&frames.ctx).announcements)
    })
}

#[trial]
fn f6_keeps_embedded_document_toolbar_and_body_as_separate_stops() {
    use craft_ui::runtime::focus::order_pane;
    use craft_ui::shell::DocumentWindow;

    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut show = |ui: &mut Ui| {
        let button = |ui: &mut Ui, name| {
            let id = Button::new(name).show(ui).response.id;
            let mut seen = seen.borrow_mut();
            seen.buttons.retain(|(previous, _)| *previous != name);
            seen.buttons.push((name, id));
        };
        AppShell::new(WindowKey::main())
            .body(|ui, _, _: &mut ()| {
                order_pane(ui, 10);
                button(ui, "Ranked");
                let rect = egui::Rect::from_min_size(egui::pos2(180.0, 100.0), egui::vec2(480.0, 350.0));
                DocumentWindow::new("Document").first_placed(rect).show(ui, |ui, _| {
                    AppShell::embedded(WindowKey::new("document"))
                        .top(Slot::new("document_tools"), |_| None, |ui, _, _: &mut ()| button(ui, "Document toolbar"))
                        .body(|ui, _, _| button(ui, "Document body"))
                        .show(ui, &mut ());
                });
            })
            .show(ui, &mut ());
    };
    let mut frames = Frames::new();
    frames.idle(4, &mut show);
    let visited = (0..8).map(|_| f6(&mut frames, &mut show, &seen, Modifiers::NONE)).collect::<Vec<_>>();
    assert!(visited.contains(&Some("Document toolbar")), "{visited:?}");
    assert!(visited.contains(&Some("Document body")), "{visited:?}");
}
