//! `DockConfig::tab_double_click_minimizes`: a double click on a panel's tab minimizes its group to its tab row and a
//! second one restores it, in a dock column and in a floating window. Off by default, so other apps keep a double
//! click that only shows the tab, and a panel turns it off for its own tab (`PanelSpec::tab_double_click_minimizes`).

use craft_behavior::Axis;
use craft_behavior::dock::{Column, DockEdge, Floating, Group, Layout, Node, PanelPlace, Permissions, SplitSize, Workspace};
use craft_keymap::Mods;
use craft_ui::contract::{Bind, BodyCx, PlainData, Tracked};
use craft_ui::docking::{DockConfig, DockPanels, PanelSpec, PanelSpecs};
use craft_ui::patterns::dock::DockArea;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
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
    bed_with(vec![4, 5], config)
}

/// The [`bed`] whose floating window holds `floating`.
fn bed_with(floating: Vec<usize>, config: DockConfig) -> (Fixture, Held) {
    let column = Column::new(vec![Group::new(vec![0, 1], 0), Group::new(vec![2], 0)]);
    let root = Node::split(Axis::X, SplitSize::FixedFirst(260.0), Node::dock(DockEdge::Start, vec![column]), Node::tabs(vec![3], 0));
    let window = Floating::single(100, floating, 0, Rect::from_min_size(Pos2::new(600.0, 100.0), Vec2::new(300.0, 300.0)));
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

/// With both double-click options on, a titled header's title keeps its own double click and minimizes no group: a
/// docked panel floats and leaves the rest of its group open, a window's only panel docks, and a title in a window of
/// two panels does nothing more. A double click on a tab, in a dock without titled headers, minimizes.
#[trial]
fn a_double_click_on_a_titled_headers_title_docks_or_floats_and_does_not_minimize() {
    let both = DockConfig::default().tab_double_click_minimizes(true).title_double_docks(true);
    let open = |workspace: &Held| [0, 1, 2, 4].into_iter().all(|panel| !state(workspace, panel).1);
    let floats = |workspace: &Held, panel| matches!(state(workspace, panel).0, PanelPlace::Floating { .. });

    let (mut titled, workspace) = bed_with(vec![4], both.clone().titled_headers(true));
    double_click_tab(&mut titled, "Panel 0");
    assert!(floats(&workspace, 0) && !floats(&workspace, 1), "a docked title's double click floats its panel alone");
    assert!(open(&workspace), "and minimizes neither the group it left nor its window");

    let (mut titled, workspace) = bed_with(vec![4], both.clone().titled_headers(true));
    // On the window's title row, clear of the actions at its end.
    let title = Pos2::new(640.0, 112.0);
    titled.advance(1.0).click_at(title).click_at(title).idle(3);
    assert!(!floats(&workspace, 4), "the double click on a window's title docks its panel");
    assert!(open(&workspace), "and minimizes no group");

    let (mut titled, workspace) = bed_with(vec![4, 5], both.clone().titled_headers(true));
    let (before, _, _) = state(&workspace, 4);
    double_click_tab(&mut titled, "Panel 4");
    assert!(state(&workspace, 4) == (before, false, true), "a title beside another in a window stays, its group open");

    let (mut tabs, workspace) = bed(both);
    for (name, panel) in [("Panel 0", 0), ("Panel 4", 4)] {
        let (before, _, _) = state(&workspace, panel);
        double_click_tab(&mut tabs, name);
        assert!(state(&workspace, panel) == (before, true, true), "{name}'s tab minimizes its group in place");
    }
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

/// A click on a tab is no first click in the workspace that replaces the one it was in, though that one shows the same
/// tab in the same state: it takes two clicks of its own to minimize the group.
#[trial]
fn a_click_before_the_workspace_is_replaced_starts_no_double_click() {
    let (mut fixture, workspace) = bed(DockConfig::default().tab_double_click_minimizes(true));
    let five = fixture.by_label("Panel 5").expect("Panel 5's tab shows").rect.center();
    fixture.advance(1.0).click_at(five);
    let next = Workspace::clone(&workspace.borrow());
    Arc::make_mut(&mut workspace.borrow_mut()).replace(next);
    fixture.click_at(five).idle(3);
    let (_, minimized, shown) = state(&workspace, 5);
    assert!(shown && !minimized, "the click in the new workspace is its first");
    double_click_tab(&mut fixture, "Panel 5");
    assert!(state(&workspace, 5).1, "two clicks in it minimize");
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

/// One step between a held click on a tab and a click on it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// A plain click on the tab.
    Click,
    /// A plain click on the other tab.
    Other,
    /// A plain click on the tab, held past the double-click time.
    Held,
    /// A click on the tab with Shift.
    Shift,
    /// A middle click on the tab, which has no close.
    Middle,
    /// A right click on the tab, whose menu Escape closes.
    Menu,
    /// A click just off the tabs.
    Off,
}

/// Only two plain clicks on one tab with no other press between them minimize its group. A held click on a tab, a step
/// and a click on the tab run at each edge where a press off the tab lies within the pointer's slop of one on it, so
/// the pointer counts the step and the click as a double click: the strip's empty room, the next tab, the body. The held
/// click picks the tab on its release, close to the last click.
#[trial]
fn only_two_plain_clicks_on_one_tab_minimize() {
    let (mut fixture, workspace) = bed(DockConfig::default().tab_double_click_minimizes(true));
    let start = workspace.borrow().clone();
    let [four, five] = ["Panel 4", "Panel 5"].map(|name| fixture.by_label(name).expect("the tab shows").rect);
    let y = four.center().y;
    // The clicked panel, and the points of the tab, the other tab and the press off the tabs.
    let edges = [
        ("the empty room", 5, Pos2::new(five.right() - 1.0, y), four.center(), Pos2::new(five.right() + 1.0, y)),
        ("the next tab", 4, Pos2::new(four.right() - 1.0, y), Pos2::new(five.left() + 1.0, y), Pos2::new(1000.0, y)),
        ("the body", 4, Pos2::new(four.center().x, four.bottom() - 1.0), five.center(), Pos2::new(four.center().x, four.bottom() + 1.0)),
    ];
    let mut broken = Vec::new();
    for (edge, panel, tab, other, off) in edges {
        for step in [Step::Click, Step::Other, Step::Held, Step::Shift, Step::Middle, Step::Menu, Step::Off] {
            *workspace.borrow_mut() = start.clone();
            // Off the tabs, so none of their tooltips comes up while the clock moves on.
            fixture.frame(vec![pointer::gone()]).advance(1.0).idle(2);
            for step in [Step::Held, step, Step::Click] {
                match step {
                    Step::Click => fixture.click_at(tab),
                    Step::Other => fixture.click_at(other),
                    Step::Off => fixture.click_at(off),
                    Step::Held => {
                        fixture.frame(vec![pointer::moved(tab)]);
                        fixture.frame(vec![pointer::press(tab)]);
                        fixture.advance(0.4);
                        fixture.frame(vec![pointer::release(tab)]);
                        &mut fixture
                    }
                    Step::Shift => fixture.hold(Modifiers::SHIFT).click_at(tab).hold(Modifiers::NONE),
                    Step::Middle => {
                        fixture.frame(vec![pointer::moved(tab)]);
                        fixture.frame(vec![pointer::middle(tab, true)]);
                        fixture.frame(vec![pointer::middle(tab, false)]);
                        &mut fixture
                    }
                    Step::Menu => {
                        fixture.frame(vec![pointer::moved(tab)]);
                        fixture.frame(vec![pointer::secondary(tab, true)]);
                        fixture.frame(vec![pointer::secondary(tab, false)]);
                        fixture.key(Key::Escape, Modifiers::NONE);
                        &mut fixture
                    }
                };
            }
            let minimized = state(&workspace, panel).1;
            if minimized != (step == Step::Click) {
                broken.push(format!("at {edge}: held click, {step:?}, click: minimized {minimized}"));
            }
        }
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}

/// In a slow frame the release of a click and the next press arrive together. A press off the tab or of another button
/// ends the double click there too.
#[trial]
fn a_press_in_the_frame_of_the_first_release_ends_the_double_click() {
    let (mut fixture, workspace) = bed(DockConfig::default().tab_double_click_minimizes(true));
    let start = workspace.borrow().clone();
    let five = fixture.by_label("Panel 5").expect("Panel 5's tab shows").rect;
    // The first click is beyond slop: one near the edge and a press past it are the empty room's own double click.
    let (first, inside) = (five.center(), Pos2::new(five.right() - 1.0, five.center().y));
    let outside = Pos2::new(five.right() + 1.0, five.center().y);
    let between = [
        ("a press in the empty room", vec![pointer::moved(outside), pointer::press(outside)], pointer::release(outside)),
        ("a middle press", vec![pointer::moved(inside), pointer::middle(inside, true)], pointer::middle(inside, false)),
    ];
    for (name, press, release) in between {
        *workspace.borrow_mut() = start.clone();
        fixture.advance(1.0).idle(2);
        fixture.frame(vec![pointer::moved(first)]);
        fixture.frame(vec![pointer::press(first)]);
        fixture.frame([vec![pointer::release(first)], press].concat());
        fixture.frame(vec![release]);
        fixture.click_at(inside).idle(3);
        assert!(!state(&workspace, 5).1, "{name} in the frame of the first release leaves the group open");
    }
}

/// The panel the open flyout shows.
type Shown = Rc<RefCell<Option<usize>>>;

/// A bed whose tabs 4 and 5, 4 in front, are in a floating window, or in the open flyout of a column collapsed to icons.
fn bed_in(flyout: bool, config: DockConfig) -> (Fixture, Held, Shown) {
    let layout = if flyout {
        let column = Column::new(vec![Group::new(vec![4, 5], 0)]).with_width(300.0).with_iconic(true);
        Layout::new(Some(Node::dock(DockEdge::End, vec![column])), Vec::new())
    } else {
        let window = Floating::single(100, vec![4, 5], 0, Rect::from_min_size(Pos2::new(600.0, 100.0), Vec2::new(300.0, 300.0)));
        Layout::new(Some(Node::tabs(vec![3], 0)), vec![window])
    };
    let workspace: Held = Rc::new(RefCell::new(Arc::new(Workspace::new(layout))));
    let open: Shown = Rc::new(RefCell::new(flyout.then_some(4)));
    let (held, shown) = (Rc::clone(&workspace), Rc::clone(&open));
    let specs = Tracked::new(Specs);
    let mut fixture = Fixture::new(move |ui| {
        let (mut layout, mut panel) = (held.borrow().clone(), *shown.borrow());
        let _ = DockArea::new("Dock", Bind::bound(&mut layout), &specs, &mut Panels, config.clone()).flyout(Bind::bound(&mut panel)).show(ui);
        *held.borrow_mut() = layout;
        *shown.borrow_mut() = panel;
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    (fixture, workspace, open)
}

/// The middle of `panel`'s tab; a flyout's column also shows its icon under the same name.
fn tab_at(fixture: &Fixture, panel: usize) -> Pos2 {
    let name = format!("Panel {panel}");
    let tabs = fixture.by_role(craft_ui::contract::Role::TAB);
    tabs.into_iter().find(|tab| fixture.tree().name_of(tab.node) == Some(name.as_str())).expect("the tab shows").rect.center()
}

/// However the events of a double click fall into frames, a plain one on a tab in front or behind minimizes an open group
/// and restores a minimized one, in a floating window and in a flyout, which shows a minimized group open and a tab
/// behind in the flyout of its own icon after the first click. One with Shift, lifted right after the second press,
/// leaves an open group open.
#[trial]
fn a_double_click_counts_however_its_events_fall_into_frames() {
    use craft_behavior::dock::Action;
    let (plain, shift) = (Modifiers::NONE, Modifiers::SHIFT);
    let mut broken = Vec::new();
    for flyout in [false, true] {
        let (mut fixture, workspace, open) = bed_in(flyout, DockConfig::default().tab_double_click_minimizes(true));
        let start = workspace.borrow().clone();
        let mut closed = start.clone();
        Arc::make_mut(&mut closed).apply(Action::set_minimized(4, true), false, |_| Permissions::ALL).expect("the group minimizes");
        for (from_open, panel, mods) in [(true, 4, plain), (true, 4, shift), (true, 5, plain), (true, 5, shift), (false, 4, plain), (false, 5, plain)]
        {
            // The four events, press and release twice, by the frames they arrive in: every split for a plain double click on
            // an open group, and the first four for the others.
            let splits = [&[1, 1, 1, 1][..], &[2, 2], &[1, 2, 1], &[4], &[2, 1, 1], &[1, 1, 2], &[3, 1], &[1, 3]];
            for &frames in &splits[..if from_open && mods.is_none() { 8 } else { 4 }] {
                *workspace.borrow_mut() = if from_open { start.clone() } else { closed.clone() };
                *open.borrow_mut() = flyout.then_some(4);
                fixture.advance(1.0).idle(4);
                let at = tab_at(&fixture, panel);
                fixture.frame(vec![pointer::moved(at)]);
                let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: mods };
                let mut events = [true, false, true, false].map(button).into_iter();
                let mut played = 0;
                for count in frames {
                    played += count;
                    // The modifier is up again once both presses are in.
                    fixture.hold(if played < 3 { mods } else { Modifiers::NONE });
                    fixture.frame(events.by_ref().take(*count).collect());
                }
                fixture.hold(Modifiers::NONE).idle(6);
                let (_, minimized, shown) = state(&workspace, panel);
                if !shown || minimized != (from_open && mods.is_none()) {
                    let case = format!("flyout {flyout}, from open {from_open}, Panel {panel}, {mods:?}, frames {frames:?}");
                    broken.push(format!("{case}: minimized {minimized}, shown {shown}"));
                }
            }
        }
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}

/// A double click takes no later pick of its tab away: once the app shows the other tab, a click, a right click and the
/// wheel each show the double-clicked one again.
#[trial]
fn a_tab_shows_again_after_its_double_click() {
    use craft_behavior::dock::{Action, Permissions};
    let mut broken = Vec::new();
    for flyout in [false, true] {
        for pick in ["click", "right click", "wheel"] {
            let (mut fixture, workspace, open) = bed_in(flyout, DockConfig::default().tab_double_click_minimizes(true).wheel_selects_tabs(true));
            let at = tab_at(&fixture, 4);
            fixture.advance(1.0).click_at(at).click_at(at).idle(4);
            assert!(state(&workspace, 4).1, "the double click minimizes the group");
            Arc::make_mut(&mut workspace.borrow_mut()).apply(Action::activate(5), false, |_| Permissions::ALL).expect("the app shows Panel 5");
            *open.borrow_mut() = flyout.then_some(5);
            fixture.advance(1.0).idle(4);
            assert!(state(&workspace, 5).2, "Panel 5 shows");
            let at = tab_at(&fixture, 4);
            fixture.frame(vec![pointer::moved(at)]);
            match pick {
                "click" => fixture.click_at(at),
                "right click" => fixture.frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::secondary(at, false)]),
                _ => fixture.frame(vec![pointer::wheel_lines(1.0)]),
            };
            fixture.idle(4);
            let (_, minimized, shown) = state(&workspace, 4);
            if !shown || minimized || (flyout && *open.borrow() != Some(4)) {
                broken.push(format!("flyout {flyout}, {pick}: shown {shown}, minimized {minimized}"));
            }
        }
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}

/// A first press that Escape or a blurred window ends is no click: the click after it shows the tab, in front or
/// behind, and leaves the group open.
#[trial]
fn a_cancelled_press_starts_no_double_click() {
    let mut broken = Vec::new();
    for flyout in [false, true] {
        for escape in [true, false] {
            for panel in [4, 5] {
                let (mut fixture, workspace, _) = bed_in(flyout, DockConfig::default().tab_double_click_minimizes(true));
                let at = tab_at(&fixture, panel);
                fixture.advance(1.0).frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
                if escape {
                    fixture.key(Key::Escape, Modifiers::NONE);
                } else {
                    fixture.frame(vec![pointer::window_blurred()]);
                }
                fixture.frame(vec![pointer::release(at)]);
                fixture.click_at(at).idle(6);
                let (_, minimized, shown) = state(&workspace, panel);
                if minimized || !shown {
                    broken.push(format!("flyout {flyout}, escape {escape}, Panel {panel}: minimized {minimized}, shown {shown}"));
                }
            }
        }
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}

/// A press in another native window ends a double click, as one in the tab's own window does: a click on a native
/// palette's tab, one in the main window and one on the tab leave the palette's group open, and without the one between
/// they minimize it.
#[trial]
fn a_press_in_another_native_window_ends_the_double_click() {
    use craft_ui_test_kit::windows::Windows;
    use egui::{ViewportId, ViewportInfo};
    let facts = |rect: Rect| ViewportInfo {
        focused: Some(true),
        inner_rect: Some(rect),
        outer_rect: Some(rect),
        native_pixels_per_point: Some(1.0),
        ..Default::default()
    };
    let palette = Rect::from_min_size(Pos2::new(700.0, 100.0), Vec2::new(300.0, 300.0));
    for between in [false, true] {
        let windows = Windows::new();
        windows.root_info(facts(Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::new(500.0, 400.0))));
        windows.child_info(facts(palette));
        let mut window = Floating::single(100, vec![4, 5], 0, Rect::from_min_size(Pos2::new(40.0, 40.0), palette.size()));
        let mut place = craft_behavior::placement::Placement::new(palette.size().into(), 1.0);
        place.position_px = Some([palette.min.x as i32, palette.min.y as i32]);
        window.native = Some(place);
        let mut workspace = Arc::new(Workspace::new(Layout::new(Some(Node::tabs(vec![3], 0)), vec![window])));
        let specs = Tracked::new(Specs);
        let mut frame = |root, child| {
            let mut tab = None;
            let out = windows.frame(root, child, |ui| {
                let config = DockConfig::default().native_windows(true).tab_double_click_minimizes(true);
                let _ = DockArea::new("Dock", Bind::bound(&mut workspace), &specs, &mut Panels, config).show(ui);
            });
            for (viewport, tree) in &out.trees {
                if *viewport != ViewportId::ROOT {
                    let node = tree.with_role(craft_ui::contract::Role::TAB).into_iter().find(|node| tree.name_of(*node) == Some("Panel 4"));
                    tab = tab.or(node.and_then(|node| tree.bounds_of(node)));
                }
            }
            let minimized = workspace.layout().floating.first().is_some_and(|window| window.groups().iter().any(|group| group.minimized));
            (tab, minimized)
        };
        for _ in 0..3 {
            frame(vec![], vec![]);
        }
        let at = frame(vec![], vec![]).0.expect("the palette's window shows Panel 4's tab").center();
        let elsewhere = Pos2::new(200.0, 200.0);
        frame(vec![], vec![pointer::moved(at)]);
        frame(vec![], vec![pointer::press(at)]);
        frame(vec![], vec![pointer::release(at)]);
        if between {
            frame(vec![pointer::moved(elsewhere), pointer::press(elsewhere)], vec![]);
            frame(vec![pointer::release(elsewhere)], vec![]);
        }
        frame(vec![], vec![pointer::press(at)]);
        frame(vec![], vec![pointer::release(at)]);
        assert_eq!(frame(vec![], vec![]).1, !between, "with a press in the main window between the clicks: {between}");
    }
}

/// The panel that is the canvas in [`a_double_click_on_a_tab_under_the_canvas_minimizes_the_upper_row`].
const CANVAS: usize = 9;

#[derive(PlainData, Default)]
struct CanvasSpecs;

impl PanelSpecs<usize> for CanvasSpecs {
    fn spec(&self, panel: &usize) -> PanelSpec {
        let spec = PanelSpec::new(format!("Panel {panel}"));
        if *panel == CANVAS { spec.canvas() } else { spec }
    }

    fn permissions(&self, panel: &usize) -> Permissions {
        if *panel == CANVAS { Permissions::PROTECTED } else { Permissions::ALL }
    }
}

/// Of two rows under the canvas the upper one minimizes to its tab strip on a double click on its tab, the lower one
/// stays where it stood, and a second double click opens it. The lowest row takes no double click
/// (storytold/photocraft#28302).
#[trial]
fn a_double_click_on_a_tab_under_the_canvas_minimizes_the_upper_row() {
    let rows = Node::split(Axis::Y, SplitSize::Ratio(0.5), Node::tabs(vec![0], 0), Node::tabs(vec![1], 0));
    let root = Node::split(Axis::Y, SplitSize::Ratio(0.4), Node::tabs(vec![CANVAS], 0), rows);
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
    let held = Rc::clone(&workspace);
    let specs = Tracked::new(CanvasSpecs);
    let config = DockConfig::default().tab_double_click_minimizes(true);
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = held.borrow().clone();
        let _ = DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut Panels, config.clone()).show(ui);
        *held.borrow_mut() = shown;
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    let tops = |fixture: &Fixture| ["Panel 0", "Panel 1"].map(|name| fixture.by_label(name).expect("the row's tab shows").rect.top());
    let open = tops(&fixture);

    double_click_tab(&mut fixture, "Panel 1");
    assert!(!workspace.borrow().layout().minimized(&1), "the lowest row stays open");
    double_click_tab(&mut fixture, "Panel 0");
    assert!(workspace.borrow().layout().minimized(&0));
    let shown = tops(&fixture);
    assert!(shown[0] > open[0] && (shown[1] - open[1]).abs() < 1.0, "the canvas grows down and the lower row stays: {open:?} to {shown:?}");
    double_click_tab(&mut fixture, "Panel 0");
    assert!(!workspace.borrow().layout().minimized(&0));
    assert!((tops(&fixture)[0] - open[0]).abs() < 1.0, "the row opens where it was");
}

/// A maximized frame draws a minimized row open, and Minimize acts on the row as the workspace has it: a double click on
/// the frame's tab, in front or behind, and the command each open the row, and a second one minimizes it again. The
/// frame stays drawn open throughout.
#[trial]
fn minimize_in_a_maximized_frame_inverts_the_state_the_workspace_has() {
    use craft_behavior::dock::Action;
    use craft_ui::docking::DockCommands;
    use craft_ui::runtime::commands::{FireSource, fire};

    /// Notes that the body of a panel in the upper row, Panel 0 or 2, is drawn.
    struct Drawn(Rc<Cell<bool>>);
    impl DockPanels<usize> for Drawn {
        fn body(&mut self, panel: &usize, _: &mut Ui, _: &mut BodyCx<'_>) {
            self.0.set(self.0.get() || [0, 2].contains(panel));
        }
    }

    for tab in [Some("Panel 0"), Some("Panel 2"), None] {
        let rows = Node::split(Axis::Y, SplitSize::Ratio(0.5), Node::tabs(vec![0, 2], 0), Node::tabs(vec![1], 0));
        let root = Node::split(Axis::Y, SplitSize::Ratio(0.4), Node::tabs(vec![CANVAS], 0), rows);
        let mut start = Workspace::new(Layout::new(Some(root), Vec::new()));
        let rights = |panel: &usize| if *panel == CANVAS { Permissions::PROTECTED } else { Permissions::ALL };
        start.apply(Action::set_minimized(0, true), false, rights).expect("the upper row minimizes");
        let workspace = Rc::new(RefCell::new(Arc::new(start)));
        let drawn = Rc::new(Cell::new(false));
        let (held, mut panels) = (Rc::clone(&workspace), Drawn(Rc::clone(&drawn)));
        let specs = Tracked::new(CanvasSpecs);
        let config = DockConfig::default().tab_double_click_minimizes(true);
        let mut fixture = Fixture::new(move |ui| {
            let mut shown = held.borrow().clone();
            let _ = DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut panels, config.clone()).maximized(0).show(ui);
            *held.borrow_mut() = shown;
        });
        fixture.room(Vec2::new(1200.0, 600.0)).settle();
        for minimized in [false, true] {
            match tab {
                Some(tab) => double_click_tab(&mut fixture, tab),
                None => {
                    assert!(fire(fixture.ctx(), DockCommands::ToggleMinimized, FireSource::Key), "Minimize is enabled");
                    fixture.idle(3);
                }
            }
            assert_eq!(workspace.borrow().layout().minimized(&0), minimized, "by a double click on {tab:?}, else by the command");
            drawn.set(false);
            fixture.idle(1);
            assert!(drawn.get(), "the maximized frame draws its body, minimized: {minimized}, {tab:?}");
        }
    }
}

/// A minimized row keeps the height it opens at when another row under the canvas closes: the area notes the row's
/// open height, not its strip's, so the rows that stay keep their heights and the row opens again as high as it was
/// (storytold/photocraft#28302).
#[trial]
fn a_minimized_row_opens_at_its_old_height_after_a_lower_row_closes() {
    use craft_behavior::dock::Action;

    let lower = Node::split(Axis::Y, SplitSize::Ratio(0.5), Node::tabs(vec![2], 0), Node::tabs(vec![3], 0));
    let rows = Node::split(Axis::Y, SplitSize::Ratio(0.4), Node::tabs(vec![1], 0), lower);
    let root = Node::split(Axis::Y, SplitSize::Ratio(0.3), Node::tabs(vec![CANVAS], 0), rows);
    let workspace = Rc::new(RefCell::new(Arc::new(Workspace::new(Layout::new(Some(root), Vec::new())))));
    let held = Rc::clone(&workspace);
    let specs = Tracked::new(CanvasSpecs);
    let config = DockConfig::default();
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = held.borrow().clone();
        let _ = DockArea::new("Dock", Bind::bound(&mut shown), &specs, &mut Panels, config.clone()).show(ui);
        *held.borrow_mut() = shown;
    });
    fixture.room(Vec2::new(1200.0, 600.0)).settle();
    let top = |fixture: &Fixture, name: &str| fixture.by_label(name).expect("the row's tab shows").rect.top();
    let height = |fixture: &Fixture| top(fixture, "Panel 2") - top(fixture, "Panel 1");
    let open = height(&fixture);
    let rights = |panel: &usize| if *panel == CANVAS { Permissions::PROTECTED } else { Permissions::ALL };
    let apply = |action: Action<usize>| {
        let mut held = workspace.borrow_mut();
        Arc::make_mut(&mut held).apply(action, false, rights).expect("the action applies");
    };

    apply(Action::set_minimized(1, true));
    fixture.idle(3);
    assert!(height(&fixture) < open, "the minimized row is lower than it opens");
    apply(Action::close(3));
    fixture.idle(3);
    apply(Action::set_minimized(1, false));
    fixture.idle(3);
    assert!((height(&fixture) - open).abs() < 1.0, "the row opens at {open}, not at {}", height(&fixture));
}
