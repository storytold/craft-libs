//! `DockConfig::tab_double_click_minimizes`: a double click on a panel's tab minimizes its group to its tab row and a
//! second one restores it, in a dock column and in a floating window. Off by default, so other apps keep a double
//! click that only shows the tab, and a panel turns it off for its own tab (`PanelSpec::tab_double_click_minimizes`).

use craft_behavior::Axis;
use craft_behavior::dock::{Column, DockEdge, Floating, Group, Layout, Node, PanelPlace, SplitSize, Workspace};
use craft_keymap::Mods;
use craft_ui::contract::{Bind, BodyCx, PlainData, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// Panel 1 keeps its tab's double click to itself.
#[derive(PlainData, Default)]
struct Specs;

impl PanelSpecs<usize> for Specs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        PanelSpec::new(format!("Panel {panel}")).tab_double_click_minimizes(*panel != 1)
    }
}

struct Panels;

impl DockPanels<usize> for Panels {
    fn body(&mut self, _: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {}
}

type Held = Rc<RefCell<Arc<Workspace<usize>>>>;

/// A Start dock column holding the group [0, 1] over the group [2], beside a framed group [3], and a floating window
/// holding [4, 5], shown with `config`.
fn bed(config: DockConfig) -> (Fixture, Held) {
    let column = Column::new(vec![Group::new(vec![0, 1], 0), Group::new(vec![2], 0)]);
    let root = Node::split(Axis::X, SplitSize::FixedFirst(260.0), Node::dock(DockEdge::Start, vec![column]), Node::tabs(vec![3], 0));
    let window = Floating::single(100, vec![4, 5], 0, Rect::from_min_size(Pos2::new(600.0, 100.0), Vec2::new(300.0, 300.0)));
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), vec![window])))));
    let held = Rc::clone(&workspace);
    let specs = Tracked::new(Specs);
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = held.borrow().clone();
        let _ = DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut Panels, config.clone()).show(ui);
        *held.borrow_mut() = shown;
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    (fixture, workspace)
}

/// Where `panel` is, and whether its group is minimized and shows it.
fn state(workspace: &Held, panel: usize) -> (PanelPlace, bool, bool) {
    let workspace = workspace.borrow();
    let layout = workspace.layout();
    let place = layout.place(&panel).expect("the panel is in the layout");
    let group = layout.group(&place).expect("the panel's group");
    let shown = group.panels.get(group.active) == Some(&panel);
    (place, group.minimized, shown)
}

/// A double click on `name`'s tab, a second after the last one, so the two never join it as a third and fourth click.
fn double_click_tab(fixture: &mut Fixture, name: &str) {
    let tab = fixture.by_label(name).unwrap_or_else(|| panic!("{name}'s tab shows")).rect.center();
    fixture.advance(1.0).click_at(tab).click_at(tab).idle(3);
}

/// With the option on, a double click on a tab minimizes its group and shows the tab, a second restores the group, in
/// a dock column and a floating window alike; neither starts a drag or floats the panel. A panel that turns it off
/// keeps its group open, and its tab still shows on the first click. Off, a double click on a tab minimizes nothing.
#[trial]
fn a_double_click_on_a_tab_minimizes_and_restores_its_group() {
    let (mut fixture, workspace) = bed(DockConfig::default().tab_double_click_minimizes(true));
    let (docked, _, _) = state(&workspace, 0);

    double_click_tab(&mut fixture, "Panel 1");
    let (place, minimized, shown) = state(&workspace, 1);
    assert!(!minimized, "the opted-out panel's tab leaves its group open");
    assert!(shown && place == docked, "its tab shows and stays docked");

    double_click_tab(&mut fixture, "Panel 0");
    let (place, minimized, shown) = state(&workspace, 0);
    assert!(minimized, "a double click on a tab minimizes its group");
    assert!(shown && place == docked, "the tab shows, and the double click neither drags nor floats it");
    assert!(!state(&workspace, 2).1, "the group below stays open");

    double_click_tab(&mut fixture, "Panel 0");
    assert!(!state(&workspace, 0).1, "a second double click restores the group");

    // Panel 4 is in front. A tab from behind is shown by the first click, which restores a minimized group; the
    // double click still lands on the other state from the one it found.
    let (floating, _, _) = state(&workspace, 5);
    double_click_tab(&mut fixture, "Panel 5");
    let (place, minimized, shown) = state(&workspace, 5);
    assert!(minimized && shown && place == floating, "a floating window's tab from behind minimizes its group in place");
    double_click_tab(&mut fixture, "Panel 4");
    let (_, minimized, shown) = state(&workspace, 4);
    assert!(!minimized && shown, "a tab from behind restores the minimized group and shows its panel");
    double_click_tab(&mut fixture, "Panel 4");
    assert!(state(&workspace, 4).1, "the front tab minimizes it");
    double_click_tab(&mut fixture, "Panel 4");
    assert!(!state(&workspace, 4).1, "and restores it");

    let (mut plain, workspace) = bed(DockConfig::default());
    for name in ["Panel 0", "Panel 5"] {
        double_click_tab(&mut plain, name);
    }
    assert!(!state(&workspace, 0).1 && !state(&workspace, 5).1, "without the option a tab's double click minimizes nothing");
}

/// The pointer counts a click after any press as a second click, so a click on the tab that slid under the pointer
/// right after a middle click closed the tab there is no double click on it, whether that tab was picked just before
/// or a while before: the group stays open. Guards the rapid closing of tabs, whose next click would otherwise minimize
/// the group.
#[trial]
fn a_click_on_the_tab_that_slid_under_a_closed_one_does_not_minimize() {
    for wait in [0.0, 1.0] {
        let (mut fixture, workspace) = bed(DockConfig::default().tab_double_click_minimizes(true).tab_close_buttons(true));
        let at = fixture.by_label("Panel 4").expect("Panel 4's tab shows").rect.center();
        let five = fixture.by_label("Panel 5").expect("Panel 5's tab shows").rect.center();
        fixture.advance(1.0).click_at(five);
        fixture.advance(wait);
        fixture.frame(vec![pointer::moved(at)]);
        fixture.frame(vec![pointer::middle(at, true)]);
        fixture.frame(vec![pointer::middle(at, false)]);
        fixture.idle(2);
        assert!(workspace.borrow().layout().place(&4).is_none(), "the middle click closes Panel 4");
        let five = fixture.by_label("Panel 5").expect("Panel 5's tab shows").rect;
        assert!(five.contains(at), "Panel 5's tab slid under the pointer");
        fixture.click_at(at).idle(3);
        let (_, minimized, shown) = state(&workspace, 5);
        assert!(shown && !minimized, "after a {wait} s wait, the click shows Panel 5 and leaves its group open");
    }
}

/// Only a plain double click minimizes: a Shift or Alt double click, held or latched by the app (a tablet's express
/// key), on a tab picked just before leaves the group open.
#[trial]
fn a_shift_double_click_on_a_tab_does_not_minimize() {
    for (held, latched, name) in
        [(Modifiers::SHIFT, Mods::NONE, "held Shift"), (Modifiers::ALT, Mods::NONE, "held Alt"), (Modifiers::NONE, Mods::SHIFT, "latched Shift")]
    {
        let (mut fixture, workspace) = bed(DockConfig::default().tab_double_click_minimizes(true));
        let five = fixture.by_label("Panel 5").expect("Panel 5's tab shows").rect.center();
        fixture.advance(1.0).click_at(five);
        fixture.hold(held).latched(latched).click_at(five).click_at(five).idle(3);
        fixture.hold(Modifiers::NONE).latched(Mods::NONE);
        assert!(!state(&workspace, 5).1, "the {name} double click leaves the group open");
    }
}

/// A right click on a tab behind shows it and opens its menu; a quick click on it after the menu closes is no double
/// click: the group stays open.
#[trial]
fn a_click_after_a_right_click_on_a_tab_does_not_minimize() {
    let (mut fixture, workspace) = bed(DockConfig::default().tab_double_click_minimizes(true));
    let five = fixture.by_label("Panel 5").expect("Panel 5's tab shows").rect.center();
    fixture.advance(1.0);
    fixture.frame(vec![pointer::moved(five)]);
    fixture.frame(vec![pointer::secondary(five, true)]);
    fixture.frame(vec![pointer::secondary(five, false)]);
    fixture.idle(2);
    assert!(fixture.by_label("Float").is_some(), "the right click opens the menu");
    fixture.key(Key::Escape, Modifiers::NONE);
    assert!(state(&workspace, 5).2, "the right click shows Panel 5");
    assert!(fixture.by_label("Float").is_none(), "Escape closes the menu");
    fixture.click_at(five).idle(3);
    assert!(!state(&workspace, 5).1, "the click after the right click leaves the group open");
}

/// The pointer counts a click after a press of any button as a second click, so a press that picks no tab or another
/// tab ends the double click: a click in the strip's empty room just past a tab, a middle click on a tab that has no
/// close, or a click on the next tab, then a click on the tab leaves the group open, whether that tab is in front or
/// behind.
#[trial]
fn a_press_that_picks_no_tab_ends_the_double_click() {
    let on = || DockConfig::default().tab_double_click_minimizes(true);
    // Panel 4 is in front and Panel 5 behind it, the last tab. The presses a pixel either side of an edge lie within the
    // pointer's slop of each other.
    let edge = |fixture: &Fixture, name: &str, right: bool, by: f32| {
        let tab = fixture.by_label(name).unwrap_or_else(|| panic!("{name}'s tab shows")).rect;
        Pos2::new(if right { tab.right() } else { tab.left() } + by, tab.center().y)
    };
    for picked_first in [true, false] {
        let (mut fixture, workspace) = bed(on());
        let five = fixture.by_label("Panel 5").expect("Panel 5's tab shows").rect.center();
        fixture.advance(1.0);
        if picked_first {
            fixture.click_at(five);
        }
        let (empty, tab) = (edge(&fixture, "Panel 5", true, 1.0), edge(&fixture, "Panel 5", true, -1.0));
        fixture.click_at(empty).click_at(tab).idle(3);
        let (_, minimized, shown) = state(&workspace, 5);
        assert!(shown && !minimized, "a click after one in the empty room shows Panel 5 and leaves its group open");
    }

    let (mut fixture, workspace) = bed(on());
    let (four, five) = (edge(&fixture, "Panel 4", true, -1.0), edge(&fixture, "Panel 5", false, 1.0));
    assert!(four.distance(five) < 4.0, "the tabs meet");
    fixture.advance(1.0).click_at(four).click_at(five).idle(3);
    let (_, minimized, shown) = state(&workspace, 5);
    assert!(shown && !minimized, "a click on Panel 5 after one on Panel 4 shows it and leaves the group open");

    let (mut fixture, workspace) = bed(on());
    let five = fixture.by_label("Panel 5").expect("Panel 5's tab shows").rect.center();
    fixture.advance(1.0);
    fixture.frame(vec![pointer::moved(five)]);
    fixture.frame(vec![pointer::middle(five, true)]);
    fixture.frame(vec![pointer::middle(five, false)]);
    fixture.click_at(five).idle(3);
    let (_, minimized, shown) = state(&workspace, 5);
    assert!(shown && !minimized, "a click on a tab from behind after a middle click on it leaves the group open");

    // A held click picks the front tab on its release, past the double-click time from its press; the middle click
    // closes nothing, and the click after it is the pointer's second.
    let (mut fixture, workspace) = bed(on());
    let four = fixture.by_label("Panel 4").expect("Panel 4's tab shows").rect.center();
    fixture.advance(1.0);
    fixture.frame(vec![pointer::moved(four)]);
    fixture.frame(vec![pointer::press(four)]);
    fixture.advance(0.4);
    fixture.frame(vec![pointer::release(four)]);
    fixture.advance(0.1);
    fixture.frame(vec![pointer::middle(four, true)]);
    fixture.frame(vec![pointer::middle(four, false)]);
    fixture.click_at(four).idle(3);
    assert!(workspace.borrow().layout().place(&4).is_some(), "the middle click closes nothing");
    assert!(!state(&workspace, 4).1, "the click after the middle click leaves the group open");
}

/// One step of a user's hand on the floating group's strip.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// A plain click on the panel's tab.
    Click(usize),
    /// A plain click on the panel's tab, held past the double-click time.
    Held(usize),
    /// A click on the panel's tab with Shift.
    Shift(usize),
    /// A middle click on the panel's tab, which has no close.
    Middle(usize),
    /// A right click on the panel's tab, whose menu Escape closes.
    Menu(usize),
    /// A click just off the tabs, where the bed's `off` says.
    Off,
}

/// Only two plain clicks on one tab with no other press between them minimize or restore its group. Every sequence of
/// three steps that ends in a click on a tab runs at each edge where a press off the tab lies within the pointer's
/// slop of one on it, so the pointer counts them as one run of clicks: the strip's empty room, the next tab, the body.
#[trial]
fn only_two_plain_clicks_on_one_tab_minimize() {
    let point = |fixture: &Fixture, panel: usize, x: f32, y: f32| {
        let tab = fixture.by_label(&format!("Panel {panel}")).expect("the panel's tab shows").rect;
        // Offsets count from the tab's right and bottom edges when negative, and from its left when positive.
        Pos2::new(if x < 0.0 { tab.right() + x } else { tab.left() + x }, if y < 0.0 { tab.bottom() + y } else { tab.center().y })
    };
    // The tab clicked and the other one, where on them, and the press off the tabs, from the clicked tab's point.
    let edges = [
        ("Panel 5's edge on the empty room", 5, 4, (-1.0, 0.0), (-1.0, 0.0), Vec2::new(2.0, 0.0)),
        ("Panel 4's edge on Panel 5's", 4, 5, (-1.0, 0.0), (1.0, 0.0), Vec2::new(0.0, 40.0)),
        ("Panel 4's edge on the body", 4, 5, (-8.0, -1.0), (8.0, -1.0), Vec2::new(0.0, 2.0)),
    ];
    let mut broken = Vec::new();
    for (edge, own, other, own_at, other_at, off) in edges {
        let steps = [Step::Click(own), Step::Click(other), Step::Held(own), Step::Shift(own), Step::Middle(own), Step::Menu(own), Step::Off];
        for first in steps {
            for second in steps {
                let (mut fixture, workspace) = bed(DockConfig::default().tab_double_click_minimizes(true));
                fixture.advance(1.0);
                let mut last = None;
                for step in [first, second, Step::Click(own)] {
                    let (_, was_minimized, _) = state(&workspace, own);
                    let was_shown = [own, other].map(|panel| state(&workspace, panel).2);
                    let at = |fixture: &Fixture, panel: usize| {
                        let (x, y) = if panel == own { own_at } else { other_at };
                        point(fixture, panel, x, y)
                    };
                    match step {
                        Step::Click(panel) => {
                            let at = at(&fixture, panel);
                            fixture.click_at(at);
                        }
                        Step::Held(panel) => {
                            let at = at(&fixture, panel);
                            fixture.frame(vec![pointer::moved(at)]);
                            fixture.frame(vec![pointer::press(at)]);
                            fixture.advance(0.4);
                            fixture.frame(vec![pointer::release(at)]);
                        }
                        Step::Shift(panel) => {
                            let at = at(&fixture, panel);
                            fixture.hold(Modifiers::SHIFT).click_at(at);
                            fixture.hold(Modifiers::NONE);
                        }
                        Step::Middle(panel) => {
                            let at = at(&fixture, panel);
                            fixture.frame(vec![pointer::moved(at)]);
                            fixture.frame(vec![pointer::middle(at, true)]);
                            fixture.frame(vec![pointer::middle(at, false)]);
                        }
                        Step::Menu(panel) => {
                            let at = at(&fixture, panel);
                            fixture.frame(vec![pointer::moved(at)]);
                            fixture.frame(vec![pointer::secondary(at, true)]);
                            fixture.frame(vec![pointer::secondary(at, false)]);
                            fixture.key(Key::Escape, Modifiers::NONE);
                        }
                        Step::Off => {
                            let at = at(&fixture, own) + off;
                            fixture.click_at(at);
                        }
                    }
                    let (_, minimized, _) = state(&workspace, own);
                    let shows_another = was_shown != [own, other].map(|panel| state(&workspace, panel).2);
                    // Showing a tab from behind restores a minimized group on its own.
                    let toggled = minimized != was_minimized && !(shows_another && was_minimized);
                    let pair = matches!(step, Step::Click(panel) if matches!(last, Some(Step::Click(l) | Step::Held(l)) if l == panel));
                    // Two clicks on the empty room are its own double click, whatever the tabs did.
                    if toggled && !pair && step != Step::Off {
                        broken.push(format!("{edge}: {first:?}, {second:?}, click: {step:?} toggled"));
                    }
                    last = Some(step);
                }
                if first == Step::Click(own) && second == first && !state(&workspace, own).1 {
                    broken.push(format!("{edge}: a double click does not minimize"));
                }
            }
        }
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}
